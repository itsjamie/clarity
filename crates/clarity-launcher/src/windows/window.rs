//! The setup window. It draws the state machine and starts attempts.

use super::{
    install::{DOWNLOAD, INSTALLED},
    setup::{Event, Problem, Reason, Setup, Step, size},
    theme::{self, Palette},
    worker::{Task, Workers},
};
use egui::{Color32, CornerRadius, Rect, Response, RichText, Stroke, Ui, Vec2, pos2, vec2};
use std::{
    cell::RefCell,
    path::PathBuf,
    rc::Rc,
    time::{Duration, Instant},
};
use tokio::sync::mpsc::error::TryRecvError;

pub const SIZE: [f32; 2] = [480., 428.];
const PAD: f32 = 36.;

/// Measures the current download, only to say how long it will take.
struct Pace {
    since: Instant,
    from: u64,
}

impl Pace {
    fn left(&self, now: u64) -> Option<Duration> {
        let took = self.since.elapsed();
        let done = now.checked_sub(self.from).filter(|bytes| *bytes > 0)?;
        (took > Duration::from_secs(4))
            .then(|| took.mul_f64(DOWNLOAD.saturating_sub(now) as f64 / done as f64))
    }
}

fn remaining(time: Duration) -> String {
    match time.as_secs() {
        0..=50 => "less than a minute left".into(),
        51..=90 => "about a minute left".into(),
        secs => format!("about {} minutes left", (secs + 30) / 60),
    }
}

pub struct Window {
    pub state: Setup,
    pub workers: Rc<RefCell<Workers>>,
    pace: Option<Pace>,
    /// The state that last took keyboard focus, so Enter always does the main thing.
    focused: Option<std::mem::Discriminant<Setup>>,
}

impl Window {
    pub fn new(state: Setup, workers: Rc<RefCell<Workers>>) -> Self {
        Self {
            state,
            workers,
            pace: None,
            focused: None,
        }
    }

    fn start(&mut self, task: Task) {
        let (step, attempt) = self.workers.borrow_mut().start(task);
        self.state.transition(Event::Start(step, attempt));
    }

    /// Follows the running attempt. This cannot be part of drawing, because a
    /// minimized window draws nothing.
    fn advance(&mut self, ctx: &egui::Context) {
        let was_working = matches!(self.state, Setup::Working(..));
        self.receive();
        match &self.state {
            Setup::Working(..) => ctx.request_repaint_after(Duration::from_millis(100)),
            Setup::Launched => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
            // The person may have turned to something else during a long download.
            Setup::Choose(Reason::Needs(_)) if was_working => {
                ctx.send_viewport_cmd(egui::ViewportCommand::RequestUserAttention(
                    egui::UserAttentionType::Informational,
                ));
            }
            Setup::Choose(_) => {}
        }
    }

    fn receive(&mut self) {
        while let Setup::Working(_, attempt) = &mut self.state {
            match attempt.try_recv() {
                Ok(event) => self.state.transition(event),
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => self.state.transition(Event::Failed(
                    Problem::Installer("Setup stopped unexpectedly".into()),
                )),
            }
        }
        match (&self.state, &self.pace) {
            (Setup::Working(Step::Downloading(now), _), pace) => {
                if pace.as_ref().is_none_or(|pace| *now < pace.from) {
                    self.pace = Some(Pace {
                        since: Instant::now(),
                        from: *now,
                    });
                }
            }
            _ => self.pace = None,
        }
    }

    pub fn show(&mut self, ui: &mut Ui) {
        let p = Palette::clarity();
        ui.painter().rect_filled(ui.max_rect(), 0., p.window);
        let first = self.focused != Some(std::mem::discriminant(&self.state));
        self.focused = Some(std::mem::discriminant(&self.state));
        let body = ui.max_rect().shrink2(vec2(PAD, 30.));
        ui.scope_builder(egui::UiBuilder::new().max_rect(body), |ui| {
            ui.spacing_mut().item_spacing = Vec2::ZERO;
            ui.add(
                egui::Image::new(egui::include_image!(
                    "../../../clarity-desktop/assets/clarity-logo.svg"
                ))
                .fit_to_exact_size(vec2(48., 48.))
                .alt_text(""),
            );
            ui.add_space(20.);
            let mut task = None;
            let mut cancel = false;
            match &self.state {
                Setup::Choose(reason) => task = choose(ui, &p, reason, first),
                Setup::Working(step, _) => cancel = working(ui, &p, *step, self.pace.as_ref()),
                Setup::Launched => {}
            }
            if let Some(task) = task {
                self.start(task);
            }
            if cancel {
                self.state.transition(Event::Cancel);
            }
        });
    }
}

impl eframe::App for Window {
    fn logic(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        self.advance(ctx);
    }

    fn ui(&mut self, ui: &mut Ui, _: &mut eframe::Frame) {
        self.show(ui);
    }
}

/// Puts something at the bottom of the window. Building it upwards would be simpler,
/// but then the Tab key and screen readers would go through it backwards. Its height
/// is only known once it is built, so the first pass measures and is not shown.
fn at_bottom<R>(ui: &mut Ui, name: &str, add: impl FnOnce(&mut Ui) -> R) -> R {
    let id = ui.id().with(name);
    let height = ui.data(|data| data.get_temp::<f32>(id));
    let space = ui.available_rect_before_wrap();
    let top = space.bottom() - height.unwrap_or_default();
    let rect = Rect::from_min_max(pos2(space.left(), top), space.max);
    let shown = ui.scope_builder(egui::UiBuilder::new().max_rect(rect), add);
    let used = shown.response.rect.height();
    if height.is_none_or(|height| (height - used).abs() > 0.5) {
        ui.data_mut(|data| data.insert_temp(id, used));
        ui.ctx()
            .request_discard("the height of the actions is known now");
    }
    shown.inner
}

fn title(ui: &mut Ui, p: &Palette, text: &str) {
    ui.label(
        RichText::new(text)
            .family(theme::bold())
            .size(22.)
            .color(p.text_bright),
    );
    ui.add_space(8.);
}

fn body(ui: &mut Ui, p: &Palette, text: &str) {
    ui.add(
        egui::Label::new(
            RichText::new(text)
                .size(14.)
                .color(p.text)
                .line_height(Some(21.)),
        )
        .wrap(),
    );
}

fn caption(ui: &mut Ui, p: &Palette, text: &str) {
    ui.add(
        egui::Label::new(
            RichText::new(text)
                .size(12.5)
                .color(p.text_dim)
                .line_height(Some(18.)),
        )
        .wrap(),
    );
}

fn focus_ring(ui: &Ui, p: &Palette, response: &Response) {
    if response.has_focus() {
        ui.painter().rect_stroke(
            response.rect.expand(3.),
            CornerRadius::same(theme::CONTROL_RADIUS + 3),
            Stroke::new(2., p.accent),
            egui::StrokeKind::Inside,
        );
    }
}

fn button(ui: &mut Ui, p: &Palette, text: &str, primary: bool) -> Response {
    let (fill, color) = if primary {
        (p.accent, p.on_accent)
    } else {
        (p.raised, p.text_bright)
    };
    let response = ui
        .scope(|ui| {
            ui.spacing_mut().button_padding = vec2(18., 9.);
            let widgets = &mut ui.visuals_mut().widgets;
            for visuals in [
                &mut widgets.inactive,
                &mut widgets.hovered,
                &mut widgets.active,
            ] {
                visuals.bg_stroke = Stroke::NONE;
                visuals.expansion = 0.;
            }
            ui.add(
                egui::Button::new(
                    RichText::new(text)
                        .family(theme::medium())
                        .size(14.)
                        .color(color),
                )
                .fill(fill)
                .corner_radius(theme::CONTROL_RADIUS)
                .min_size(vec2(0., 38.)),
            )
        })
        .inner;
    if response.hovered() {
        ui.painter().rect_filled(
            response.rect,
            theme::CONTROL_RADIUS,
            Color32::from_white_alpha(14),
        );
    }
    focus_ring(ui, p, &response);
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// A text button for the expert path.
fn link(ui: &mut Ui, p: &Palette, text: &str) -> Response {
    let response = ui
        .add(
            egui::Button::new(
                RichText::new(text)
                    .family(theme::medium())
                    .size(13.)
                    .color(p.accent_text),
            )
            .frame(false)
            .min_size(vec2(0., 28.)),
        )
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    if response.hovered() {
        let y = response.rect.center().y + 8.;
        ui.painter()
            .hline(response.rect.x_range(), y, Stroke::new(1., p.accent_text));
    }
    focus_ring(ui, p, &response);
    response
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Action {
    Install,
    Reinstall,
    Check,
    Choose,
}

impl Action {
    fn downloads(self) -> bool {
        matches!(self, Self::Install | Self::Reinstall)
    }

    /// Choosing ends without a task when the person closes the file dialog.
    fn task(self) -> Option<Task> {
        match self {
            Self::Install => Some(Task::Install),
            Self::Reinstall => Some(Task::Reinstall),
            Self::Check => Some(Task::Start),
            Self::Choose => select().map(Task::Use),
        }
    }
}

/// What the window says and offers for each reason. The main action is the one
/// that can help: a blocked or finished installation is not downloaded again.
struct Offer {
    heading: &'static str,
    main: (&'static str, Action),
    /// Another way, where that can help.
    other: Option<(&'static str, Action)>,
}

fn offer(reason: &Reason) -> Offer {
    let install = |heading, label, other| Offer {
        heading,
        main: (label, Action::Install),
        other: Some((other, Action::Choose)),
    };
    let check = |heading, label, other| Offer {
        heading,
        main: (label, Action::Check),
        other,
    };
    const OWN: &str = "Use a copy I already installed…";
    match reason {
        Reason::Cancelled | Reason::Needs(Problem::Missing) => install(
            "Set up voice and screen sharing",
            "Download and install",
            OWN,
        ),
        Reason::Needs(Problem::NotRuntime | Problem::Unusable(_)) => install(
            "This GStreamer won’t work",
            "Download and install",
            "Choose another copy…",
        ),
        Reason::Needs(Problem::OwnCopy(_)) => check(
            "Setup isn’t quite done",
            "Check again",
            Some(("Download and install again", Action::Reinstall)),
        ),
        Reason::Needs(Problem::Busy) => check("Setup is already running", "Check again", None),
        Reason::Needs(Problem::Blocked(_)) => {
            check("Windows blocked GStreamer", "Check again", None)
        }
        Reason::Needs(Problem::App(_)) => check("Clarity Share didn’t open", "Try again", None),
        Reason::Needs(
            Problem::Offline(_)
            | Problem::Unavailable(_)
            | Problem::Damaged
            | Problem::NoSpace { .. }
            | Problem::Installer(_),
        ) => install("Setup didn’t finish", "Try again", OWN),
    }
}

fn choose(ui: &mut Ui, p: &Palette, reason: &Reason, first: bool) -> Option<Task> {
    let offer = offer(reason);
    let (text, detail) = match reason {
        Reason::Needs(problem) => (problem.message(), problem.detail()),
        Reason::Cancelled => (
            "Setup was stopped. Clarity Share needs GStreamer to play and share sound and video."
                .into(),
            None,
        ),
    };
    title(ui, p, offer.heading);
    body(ui, p, &text);
    if let Some(detail) = detail {
        ui.add_space(10.);
        egui::ScrollArea::vertical()
            .max_height(54.)
            .show(ui, |ui| caption(ui, p, detail));
    }
    at_bottom(ui, offer.heading, |ui| {
        let mut chosen = None;
        let (label, action) = offer.main;
        let main = button(ui, p, label, true);
        if first {
            main.request_focus();
        }
        if main.clicked() {
            chosen = Some(action);
        }
        if action.downloads() {
            ui.add_space(12.);
            caption(
                ui,
                p,
                &format!(
                    "{} from gstreamer.freedesktop.org. It’s installed for your account only and doesn’t need an administrator.",
                    size(DOWNLOAD)
                ),
            );
        }
        if let Some((label, action)) = offer.other {
            ui.add_space(14.);
            if link(ui, p, label).clicked() {
                chosen = Some(action);
            }
        }
        chosen
    })
    .and_then(Action::task)
}

fn working(ui: &mut Ui, p: &Palette, step: Step, pace: Option<&Pace>) -> bool {
    let (heading, text, progress) = match step {
        Step::Starting => (
            "Getting Clarity Share ready",
            "This takes a little longer the first time.".to_owned(),
            None,
        ),
        Step::Downloading(now) => {
            let done = size(now.min(DOWNLOAD));
            let mut text = format!("{} of {}", done.trim_end_matches(" MB"), size(DOWNLOAD));
            if let Some(left) = pace.and_then(|pace| pace.left(now)) {
                text += &format!(", {}", remaining(left));
            }
            (
                "Downloading GStreamer",
                text,
                Some(now as f32 / DOWNLOAD as f32),
            )
        }
        Step::Reconnecting(now) => (
            "Waiting for the connection",
            format!(
                "{} of {} are here. The download goes on when you’re back online.",
                size(now).trim_end_matches(" MB"),
                size(DOWNLOAD)
            ),
            Some(now as f32 / DOWNLOAD as f32),
        ),
        Step::Installing(now) => (
            "Installing GStreamer",
            "This takes about a minute.".to_owned(),
            Some((now as f32 / INSTALLED as f32).min(1.)),
        ),
        Step::Checking => (
            "Checking sound and video",
            "This takes a few seconds.".to_owned(),
            None,
        ),
        Step::Opening => ("Opening Clarity Share", String::new(), None),
    };
    title(ui, p, heading);
    ui.add_space(12.);
    bar(ui, p, heading, progress);
    ui.add_space(12.);
    body(ui, p, &text);
    step.stoppable()
        && at_bottom(ui, "cancel", |ui| {
            let button = button(ui, p, "Cancel", false);
            ui.add_space(8.);
            button.clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape))
        })
}

/// Known progress fills; unknown progress moves, or rests under reduced motion.
fn bar(ui: &mut Ui, p: &Palette, label: &str, progress: Option<f32>) {
    let (rect, response) =
        ui.allocate_exact_size(vec2(ui.available_width(), 6.), egui::Sense::hover());
    ui.painter().rect_filled(rect, 3., p.input);
    let (from, to) = match progress {
        Some(done) => (0., done.clamp(0.012, 1.)),
        None if reduced_motion() => (0., 0.4),
        None => {
            ui.ctx().request_repaint();
            let t = (ui.input(|i| i.time) / 1.4).fract() as f32;
            ((t * 1.4 - 0.4).max(0.), (t * 1.4).min(1.))
        }
    };
    let fill = egui::Rect::from_x_y_ranges(
        rect.left() + rect.width() * from..=rect.left() + rect.width() * to,
        rect.y_range(),
    );
    ui.painter().rect_filled(fill, 3., p.accent);
    let label = label.to_owned();
    response.widget_info(|| {
        let mut info = egui::WidgetInfo::labeled(egui::WidgetType::ProgressIndicator, true, &label);
        info.value = progress.map(|done| (f64::from(done) * 100.).floor());
        info
    });
}

/// The "Animation effects" switch in Windows settings.
fn reduced_motion() -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        SPI_GETCLIENTAREAANIMATION, SystemParametersInfoW,
    };
    let mut animate: windows_sys::core::BOOL = 1;
    // SAFETY: this query writes one BOOL.
    unsafe { SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, (&raw mut animate).cast(), 0) };
    animate == 0
}

/// Asks for a file in an installed runtime, because every installation has it in
/// the same place. Returns the installation's folder.
fn select() -> Option<PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    use windows_sys::Win32::UI::Controls::Dialogs::*;
    let mut path = vec![0u16; 32768];
    let mut dialog = OPENFILENAMEW {
        lStructSize: size_of::<OPENFILENAMEW>() as u32,
        lpstrTitle: windows_sys::w!("Choose gstreamer-1.0-0.dll in GStreamer’s bin folder"),
        lpstrFilter: windows_sys::w!("GStreamer\0gstreamer-1.0-0.dll\0"),
        lpstrFile: path.as_mut_ptr(),
        nMaxFile: path.len() as u32,
        Flags: OFN_NOCHANGEDIR | OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST,
        ..Default::default()
    };
    // SAFETY: the strings and the output buffer live through this synchronous call.
    if unsafe { GetOpenFileNameW(&mut dialog) } == 0 {
        return None;
    }
    let end = path.iter().position(|c| *c == 0)?;
    let file = PathBuf::from(std::ffi::OsString::from_wide(&path[..end]));
    Some(file.parent()?.parent()?.to_owned())
}

/// Opens the window and returns when it closes.
pub fn open(state: Setup, workers: Rc<RefCell<Workers>>) -> eframe::Result {
    let icon = egui_extras::image::load_svg_bytes(
        include_bytes!("../../../clarity-desktop/assets/clarity-logo.svg"),
        &Default::default(),
    )
    .expect("bundled Clarity logo");
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size(SIZE)
            .with_resizable(false)
            .with_maximize_button(false)
            .with_icon(egui::IconData {
                width: icon.width() as u32,
                height: icon.height() as u32,
                rgba: icon
                    .pixels
                    .iter()
                    .flat_map(|c| c.to_srgba_unmultiplied())
                    .collect(),
            }),
        centered: true,
        ..Default::default()
    };
    eframe::run_native(
        "Clarity Share",
        options,
        Box::new(move |cc| {
            theme::install_fonts(&cc.egui_ctx);
            egui_extras::install_image_loaders(&cc.egui_ctx);
            Ok(Box::new(Window::new(state, workers)))
        }),
    )
}

/// The last resort when no window can be drawn, for example without a graphics
/// driver: a system message still says what is missing.
pub fn system_message(problem: &Problem) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{MB_ICONWARNING, MB_OK, MessageBoxW};
    let text = format!(
        "{}\n\nInstall GStreamer {} (MSVC x86_64) from gstreamer.freedesktop.org, then open Clarity Share again.",
        problem.message(),
        super::install::VERSION
    );
    let wide: Vec<u16> = text.encode_utf16().chain([0]).collect();
    // SAFETY: both strings are null-terminated and outlive the call.
    unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            wide.as_ptr(),
            windows_sys::w!("Clarity Share"),
            MB_OK | MB_ICONWARNING,
        )
    };
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::accesskit;
    use tokio::sync::mpsc::unbounded_channel;

    #[test]
    fn remaining_time_is_rounded_to_what_people_say() {
        for (seconds, text) in [
            (0, "less than a minute left"),
            (50, "less than a minute left"),
            (60, "about a minute left"),
            (90, "about a minute left"),
            (91, "about 2 minutes left"),
            (330, "about 6 minutes left"),
        ] {
            assert_eq!(remaining(Duration::from_secs(seconds)), text);
        }
    }

    #[test]
    fn a_download_says_how_long_only_once_it_knows() {
        let pace = |ago, from| Pace {
            since: Instant::now() - Duration::from_secs(ago),
            from,
        };
        assert!(pace(1, 0).left(50_000_000).is_none());
        assert!(pace(30, 50).left(50).is_none());
        let left = pace(10, 0).left(DOWNLOAD / 2).unwrap().as_secs();
        assert!((9..=11).contains(&left), "{left}");
    }

    /// What a screen reader goes through, in its order: role, name and value.
    fn read_out(state: Setup) -> Vec<(accesskit::Role, String, Option<f64>)> {
        let ctx = egui::Context::default();
        theme::install_fonts(&ctx);
        ctx.enable_accesskit();
        let mut window = Window::new(state, Rc::default());
        let screen = Rect::from_min_size(egui::Pos2::ZERO, SIZE.into());
        let input = || egui::RawInput {
            screen_rect: Some(screen),
            ..Default::default()
        };
        // Fonts are ready from the second frame on.
        ctx.run_ui(input(), |_| {}).drop_without_applying_deltas();
        let mut output = ctx.run_ui(input(), |ui| window.show(ui));
        let update = output.platform_output.accesskit_update.take().unwrap();
        output.drop_without_applying_deltas();
        let nodes: std::collections::HashMap<_, _> = update.nodes.into_iter().collect();
        let mut left = vec![update.tree.unwrap().root];
        let mut read = Vec::new();
        while let Some(id) = left.pop() {
            let node = &nodes[&id];
            left.extend(node.children().iter().rev());
            let name = node.label().or(node.value()).unwrap_or_default();
            read.push((node.role(), name.to_owned(), node.numeric_value()));
        }
        read
    }

    #[test]
    fn the_window_is_read_from_top_to_bottom() {
        let read = read_out(Setup::Choose(Reason::Needs(Problem::Missing)));
        let place = |name: &str| {
            read.iter()
                .position(|(_, text, _)| text.starts_with(name))
                .unwrap_or_else(|| panic!("no {name}: {read:?}"))
        };
        let order = [
            "Set up voice and screen sharing",
            "Clarity Share uses GStreamer",
            "Download and install",
            "541 MB from",
            "Use a copy I already installed",
        ]
        .map(place);
        assert!(order.is_sorted(), "{order:?}");
    }

    #[test]
    fn progress_is_announced_in_percent() {
        let attempt = unbounded_channel().1;
        let read = read_out(Setup::Working(Step::Downloading(DOWNLOAD / 4), attempt));
        let bar = read
            .iter()
            .find(|(role, ..)| *role == accesskit::Role::ProgressIndicator)
            .unwrap();
        assert_eq!(bar.1, "Downloading GStreamer");
        assert!(matches!(bar.2, Some(24. | 25.)), "{bar:?}");
    }

    #[test]
    fn a_hidden_window_follows_its_attempt_and_asks_for_attention() {
        let hidden = |window: &mut Window| -> Vec<egui::ViewportCommand> {
            let ctx = egui::Context::default();
            let input = egui::RawInput::default();
            let mut output = ctx.run_logic(&input, |ctx| window.advance(ctx));
            output
                .viewport_commands
                .remove(&egui::ViewportId::ROOT)
                .unwrap_or_default()
        };
        let working = || {
            let (tx, rx) = unbounded_channel();
            let state = Setup::Working(Step::Downloading(1), rx);
            (tx, Window::new(state, Rc::default()))
        };
        let (tx, mut window) = working();
        tx.send(Event::Step(Step::Checking)).unwrap();
        assert!(hidden(&mut window).is_empty());
        assert!(matches!(window.state, Setup::Working(Step::Checking, _)));
        tx.send(Event::Launched).unwrap();
        assert!(matches!(
            hidden(&mut window)[..],
            [egui::ViewportCommand::Close]
        ));
        let (tx, mut window) = working();
        tx.send(Event::Failed(Problem::Damaged)).unwrap();
        assert!(matches!(
            hidden(&mut window)[..],
            [egui::ViewportCommand::RequestUserAttention(_)]
        ));
        // Once, not on every frame.
        assert!(hidden(&mut window).is_empty());
    }

    #[test]
    fn every_problem_offers_a_way_on_and_never_downloads_what_is_here() {
        for (name, state) in states() {
            let Setup::Choose(reason) = &state else {
                continue;
            };
            let Offer { main, other, .. } = offer(reason);
            let downloads = main.1.downloads();
            let expected = !matches!(name, "blocked" | "app" | "own-copy" | "busy");
            assert_eq!(downloads, expected, "{name}");
            assert!(other.is_none_or(|(_, action)| action != main.1), "{name}");
        }
    }

    /// Every state, in the order a person could meet them.
    fn states() -> Vec<(&'static str, Setup)> {
        // The sender is leaked, so the attempt stays open while its picture is taken.
        let working = |step| {
            let (tx, rx) = unbounded_channel();
            std::mem::forget(tx);
            Setup::Working(step, rx)
        };
        let needs = |problem| Setup::Choose(Reason::Needs(problem));
        vec![
            ("starting", working(Step::Starting)),
            ("first", needs(Problem::Missing)),
            ("downloading", working(Step::Downloading(212_000_000))),
            ("reconnecting", working(Step::Reconnecting(212_000_000))),
            ("installing", working(Step::Installing(190_000_000))),
            ("checking", working(Step::Checking)),
            ("opening", working(Step::Opening)),
            ("cancelled", Setup::Choose(Reason::Cancelled)),
            ("offline", needs(Problem::Offline("error sending request: client error (Connect): dns error: No such host is known. (os error 11001)".into()))),
            ("blocked", needs(Problem::Blocked(r"C:\Program Files\gstreamer\1.0\msvc_x86_64 failed the media check (exit code: 0xc0e90002).".into()))),
            ("space", needs(Problem::NoSpace { needed: 1_093_105_242, free: 412_000_000 })),
            ("damaged", needs(Problem::Damaged)),
            ("unusable", needs(Problem::Unusable(r"C:\Program Files\gstreamer\1.0\msvc_x86_64 failed the media check (exit code: 1). Error: Expected GStreamer 1.28 or newer, found 1.24".into()))),
            ("wrong-file", needs(Problem::NotRuntime)),
            ("own-copy", needs(Problem::OwnCopy(r"C:\Users\me\AppData\Local\Clarity\gstreamer\1.28.9 did not finish the media check in 120 seconds.".into()))),
            ("busy", needs(Problem::Busy)),
            ("app", needs(Problem::App("Clarity Share stopped while starting (exit code: 0xc0000135)".into()))),
        ]
    }

    struct Gallery {
        window: Window,
        left: std::vec::IntoIter<(&'static str, Setup)>,
        name: &'static str,
        frames: u32,
        folder: PathBuf,
    }

    impl eframe::App for Gallery {
        fn ui(&mut self, ui: &mut Ui, _: &mut eframe::Frame) {
            self.window.show(ui);
            self.frames += 1;
            ui.ctx().request_repaint();
            if self.frames == 6 {
                ui.ctx()
                    .send_viewport_cmd(egui::ViewportCommand::Screenshot(Default::default()));
            }
            let picture = ui.input(|input| {
                input.events.iter().find_map(|event| match event {
                    egui::Event::Screenshot { image, .. } => Some(image.clone()),
                    _ => None,
                })
            });
            let Some(picture) = picture else { return };
            let file =
                std::fs::File::create(self.folder.join(format!("{}.png", self.name))).unwrap();
            let [width, height] = picture.size.map(|side| side as u32);
            let mut encoder = png::Encoder::new(file, width, height);
            encoder.set_color(png::ColorType::Rgba);
            let bytes: Vec<u8> = picture.pixels.iter().flat_map(|c| c.to_array()).collect();
            encoder
                .write_header()
                .unwrap()
                .write_image_data(&bytes)
                .unwrap();
            match self.left.next() {
                Some((name, state)) => {
                    self.name = name;
                    self.window = Window::new(state, Rc::default());
                    self.frames = 0;
                }
                None => ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close),
            }
        }
    }

    /// Minimizes itself, then its attempt succeeds.
    struct Minimized(Window, Option<tokio::sync::mpsc::UnboundedSender<Event>>);

    impl eframe::App for Minimized {
        fn logic(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
            self.0.logic(ctx, frame);
            if ctx.input(|input| input.viewport().minimized) == Some(true)
                && let Some(tx) = self.1.take()
            {
                std::thread::spawn(move || {
                    std::thread::sleep(Duration::from_millis(500));
                    tx.send(Event::Launched).unwrap();
                });
            }
        }

        fn ui(&mut self, ui: &mut Ui, _: &mut eframe::Frame) {
            self.0.show(ui);
            ui.ctx()
                .send_viewport_cmd(egui::ViewportCommand::Minimized(true));
        }
    }

    #[test]
    #[ignore = "opens a window for a moment"]
    fn a_minimized_window_closes_when_clarity_opens() {
        let (tx, rx) = unbounded_channel();
        std::thread::spawn(|| {
            std::thread::sleep(Duration::from_secs(20));
            eprintln!("the minimized window never closed");
            std::process::exit(1);
        });
        let window = Window::new(Setup::Working(Step::Checking, rx), Rc::default());
        let app = Box::new(Minimized(window, Some(tx)));
        let start = |cc: &eframe::CreationContext| {
            theme::install_fonts(&cc.egui_ctx);
            egui_extras::install_image_loaders(&cc.egui_ctx);
            Ok(app as Box<dyn eframe::App>)
        };
        eframe::run_native("Clarity setup test", options(), Box::new(start)).unwrap();
    }

    /// A window that may run outside the main thread and does not take the focus.
    fn options() -> eframe::NativeOptions {
        use winit::platform::windows::EventLoopBuilderExtWindows;
        eframe::NativeOptions {
            viewport: egui::ViewportBuilder::default()
                .with_inner_size(SIZE)
                .with_active(false),
            event_loop_builder: Some(Box::new(|builder| {
                builder.with_any_thread(true);
            })),
            ..Default::default()
        }
    }

    #[test]
    #[ignore = "opens a window; saves one picture per state in CLARITY_SETUP_SHOTS"]
    fn pictures_of_every_state() {
        let folder = PathBuf::from(std::env::var_os("CLARITY_SETUP_SHOTS").expect("a folder"));
        std::fs::create_dir_all(&folder).unwrap();
        let mut left = states().into_iter();
        let (name, state) = left.next().unwrap();
        eframe::run_native(
            "Clarity setup pictures",
            options(),
            Box::new(move |cc| {
                theme::install_fonts(&cc.egui_ctx);
                egui_extras::install_image_loaders(&cc.egui_ctx);
                Ok(Box::new(Gallery {
                    window: Window::new(state, Rc::default()),
                    left,
                    name,
                    frames: 0,
                    folder,
                }))
            }),
        )
        .unwrap();
    }
}
