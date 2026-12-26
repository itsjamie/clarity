//! Choosing what to share, in a room and in a call: everything there is as
//! pictures, and in one row below them how it is shared.
//!
//! One wrong click must not show anybody the wrong window. So a click only
//! chooses, and the button shares it. Whoever is sure clicks twice.
use crate::{
    icons::Icon,
    share_check::{Gap, UNAVAILABLE},
    theme::Palette,
    ui::{
        self, Actions, IconButton, PictureTile, Sheet, Tone, by_keyboard, ends, field_label,
        hairline, keyed, note, segmented, sheet_room, sheet_text,
    },
};
use clarity_client::{
    CaptureError, CaptureRequest, CaptureStream, SharingGap, SourceConfig, SyntheticSource,
    VideoFrame,
};
#[cfg(windows)]
use clarity_client::{CaptureSource, CaptureTarget};
use clarity_identity::CaptureProfile;
use egui::{
    ColorImage, Context, Event, Id, Sense, TextureHandle, TextureOptions, Ui, UiBuilder, vec2,
};
use tokio::{
    runtime::Handle,
    sync::{
        mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel},
        oneshot,
    },
};

/// Where the opened source arrives.
pub type Ticket = oneshot::Receiver<Result<SourceConfig, CaptureError>>;

/// What makes the pictures, and the app to wake when they are there.
pub type Helper<'a> = (&'a Handle, &'a Context);

/// Whether the picture is good for text or for motion. The settings, a new
/// room and a call ask with the same words.
pub fn best_for(ui: &mut Ui, pal: &Palette, now: CaptureProfile) -> Option<CaptureProfile> {
    let profiles = [CaptureProfile::Text, CaptureProfile::Motion].map(|p| (p, p.title()));
    segmented(ui, pal, "Best for", &profiles, now)
}

/// What [`best_for`] means.
pub fn about_profile(profile: CaptureProfile) -> &'static str {
    match profile {
        CaptureProfile::Text => "Small text stays sharp, at 30 frames per second.",
        CaptureProfile::Motion => "Games and videos stay smooth, at 60 frames per second.",
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum What {
    #[cfg(windows)]
    Captured(CaptureSource),
    /// The desktop has a picker of its own.
    #[cfg(not(windows))]
    Desktop,
    /// Trying a debug build must not show anybody a real screen. Release
    /// builds never offer these.
    Pattern(&'static str, SyntheticSource),
}

#[cfg(any(not(windows), test, debug_assertions))]
const DESKTOP: &str = "Screen or window";

// The system picker on Linux offers a single entry for both kinds of source.
#[cfg(any(test, debug_assertions))]
pub const DEMO_WINDOW: &str = if cfg!(windows) {
    "Evening walk"
} else {
    DESKTOP
};
#[cfg(any(test, debug_assertions))]
pub const DEMO_DISPLAY: &str = if cfg!(windows) { "Display 2" } else { DESKTOP };

impl What {
    /// Everything on this computer now.
    fn all() -> Vec<Self> {
        if crate::trial() {
            return Self::patterns();
        }
        #[cfg(windows)]
        let all = clarity_client::capture_sources().into_iter();
        #[cfg(windows)]
        return all.map(Self::Captured).collect();
        #[cfg(not(windows))]
        vec![Self::Desktop]
    }

    fn patterns() -> Vec<Self> {
        let pattern = |name, width, height| {
            let source = SyntheticSource {
                width,
                height,
                frame_rate: 30,
            };
            Self::Pattern(name, source)
        };
        vec![
            pattern("Test pattern", 1920, 1080),
            pattern("Square test pattern", 720, 720),
        ]
    }

    /// Things that are not from this computer. A picture of the real list
    /// would show what somebody has open.
    #[cfg(any(test, debug_assertions))]
    fn made_up() -> Vec<Self> {
        #[cfg(not(windows))]
        return vec![Self::Desktop];
        #[cfg(windows)]
        [
            (
                CaptureTarget::Display(1),
                "Display 1",
                "2560 × 1440 · 144 Hz · main",
            ),
            (
                CaptureTarget::Display(2),
                DEMO_DISPLAY,
                "1920 × 1080 · 60 Hz",
            ),
            (
                CaptureTarget::Window(3),
                "Ridge loop | Trail maps",
                "Browser",
            ),
            (
                CaptureTarget::Window(4),
                "packing-list.txt",
                "Notepad · minimized",
            ),
            (
                CaptureTarget::Window(5),
                "Cabin weekend in September: who sleeps where.ods",
                "Sheets",
            ),
            (CaptureTarget::Window(6), DEMO_WINDOW, "Music"),
        ]
        .map(|(target, name, detail)| {
            Self::Captured(CaptureSource {
                target,
                name: name.into(),
                detail: detail.into(),
            })
        })
        .into()
    }

    /// Whether `now` is the same thing, whatever it is called by now.
    fn is_still(&self, now: &Self) -> bool {
        match (self, now) {
            #[cfg(windows)]
            (Self::Captured(this), Self::Captured(now)) => this.is_still(now),
            _ => self == now,
        }
    }

    /// How it looks now, sharp enough for a tile where the display enlarges
    /// everything. The app of a window can take its time.
    fn still(&self) -> Option<VideoFrame> {
        match self {
            #[cfg(windows)]
            Self::Captured(source) => source.target.still(640, 360),
            _ => None,
        }
    }

    fn name(&self) -> &str {
        match self {
            #[cfg(windows)]
            Self::Captured(source) => &source.name,
            #[cfg(not(windows))]
            Self::Desktop => DESKTOP,
            Self::Pattern(name, _) => name,
        }
    }

    fn caption(&self) -> String {
        match self {
            #[cfg(windows)]
            Self::Captured(_) if self.minimized() => "Minimized. Open it first.".into(),
            #[cfg(windows)]
            Self::Captured(source) => source.detail.clone(),
            #[cfg(not(windows))]
            Self::Desktop => "Your desktop asks which one.".into(),
            Self::Pattern(_, pattern) => format!("{} × {}", pattern.width, pattern.height),
        }
    }

    /// It has no picture to send. Open again, it can be shared.
    fn minimized(&self) -> bool {
        match self {
            #[cfg(windows)]
            Self::Captured(source) => source.detail.ends_with("minimized"),
            _ => false,
        }
    }

    fn is_window(&self) -> bool {
        match self {
            #[cfg(windows)]
            Self::Captured(source) => matches!(source.target, CaptureTarget::Window(_)),
            _ => false,
        }
    }

    /// Opens it for whoever holds the ticket: dropping that closes it again. Also returns what it is
    /// called, if the system tells. None without a `helper`, except for a made-up picture.
    pub fn open(self, helper: Option<Helper>) -> Option<(Option<String>, Ticket)> {
        let (mut tx, ticket) = oneshot::channel();
        #[cfg_attr(not(windows), allow(unused_mut))]
        let mut request = CaptureRequest {
            show_cursor: true,
            ..Default::default()
        };
        let name = match self {
            Self::Pattern(name, pattern) => {
                let _ = tx.send(Ok(SourceConfig::Synthetic(pattern)));
                return Some((Some(name.to_owned()), ticket));
            }
            #[cfg(windows)]
            Self::Captured(source) => {
                request.target = Some(source.target);
                Some(source.name)
            }
            #[cfg(not(windows))]
            Self::Desktop => None,
        };
        let (rt, ctx) = helper?;
        let wake = ctx.clone();
        rt.spawn(async move {
            tokio::select! {
                biased;
                _ = tx.closed() => {}
                result = CaptureStream::open(request) => {
                    let _ = tx.send(result.map(SourceConfig::Screen));
                    wake.request_repaint();
                }
            }
        });
        Some((name, ticket))
    }

    /// The same for the same thing in the next list.
    fn id(&self) -> Id {
        match self {
            #[cfg(windows)]
            Self::Captured(source) => Id::new(source.target),
            other => Id::new(other.name()),
        }
    }
}

/// What was shared last. It stands first the next time.
#[derive(Default)]
pub struct Recent(Vec<What>);

impl Recent {
    const MOST: usize = 2;

    fn has(&self, what: &What) -> bool {
        self.0.iter().any(|old| old.is_still(what))
    }

    fn remember(&mut self, what: &What) {
        // Where the desktop asks, there is nothing else to choose.
        #[cfg(not(windows))]
        if *what == What::Desktop {
            return;
        }
        self.0.retain(|old| !old.is_still(what));
        self.0.insert(0, what.clone());
        self.0.truncate(Self::MOST);
    }
}

struct Offer {
    what: What,
    recent: bool,
    /// How it looked when the picker asked.
    picture: Option<TextureHandle>,
}

/// What somebody chose from the list so far.
///
/// ```text
/// any      --choose-->                    Made
/// Made     --look again, still there-->   Made, whatever it is called by now
/// Made     --look again, gone-->          Gone
/// Made     --share, still there-->        Made, and shared
/// Made     --share, gone-->               Gone, and nothing is shared
/// Gone     --look again-->                Gone, until something else is chosen
/// ```
///
/// A window that was minimized or that now belongs to another app counts as
/// gone, and so does a display after a change of layout.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Choice {
    Nothing,
    /// What is at this place in the list.
    Made(usize),
    Gone,
}

/// Where a list comes from, to look there again.
#[derive(Clone, Copy)]
struct Origin {
    all: fn() -> Vec<What>,
    /// Why none of it can be shared, if that is so.
    gap: fn() -> Option<SharingGap>,
}

/// What there is to share, and what of it was chosen. Dropping it ends the
/// pictures that are still being made, so none is after the picker has closed.
pub struct List {
    offers: Vec<Offer>,
    choice: Choice,
    news: UnboundedReceiver<News>,
    origin: Origin,
}

/// What takes a moment to find out about a list.
enum News {
    /// How the thing at this place looks.
    Picture(usize, VideoFrame),
    /// Nothing can be shared here.
    Gap(SharingGap),
}

impl List {
    /// What was shared last comes first, and what can't be shared right now
    /// last. The only thing there is needs no choice.
    fn new(origin: Origin, news: UnboundedReceiver<News>, recent: &Recent) -> Self {
        let mut all = (origin.all)();
        all.sort_by_key(|what| (what.minimized(), !recent.has(what)));
        let offer = |what| Offer {
            recent: recent.has(&what),
            what,
            picture: None,
        };
        let offers: Vec<_> = all.into_iter().map(offer).collect();
        let choice = match offers[..] {
            [Offer { ref what, .. }] if !what.minimized() => Choice::Made(0),
            _ => Choice::Nothing,
        };
        Self {
            offers,
            choice,
            news,
            origin,
        }
    }

    /// Looks what is on this computer now. Pictures of it follow one by one,
    /// or `gap` says why none of it can be shared. That may take its time.
    pub fn find(helper: Helper, recent: &Recent, gap: fn() -> Option<SharingGap>) -> Self {
        let all = What::all;
        Self::look(Origin { all, gap }, helper, recent)
    }

    fn look(origin: Origin, (rt, ctx): Helper, recent: &Recent) -> Self {
        let (tx, news) = unbounded_channel();
        let list = Self::new(origin, news, recent);
        let all: Vec<_> = list.offers.iter().map(|offer| offer.what.clone()).collect();
        let wake = ctx.clone();
        rt.spawn_blocking(move || {
            find_out((origin.gap)(), &all, What::still, &tx, || {
                wake.request_repaint();
            });
        });
        list
    }

    /// Looks again. The pictures from before stand in until the new ones are
    /// there, and the choice stays if what was chosen is still there.
    pub fn again(&self, helper: Helper, recent: &Recent) -> Self {
        Self::look(self.origin, helper, recent).after(self)
    }

    fn after(mut self, before: &Self) -> Self {
        for offer in &mut self.offers {
            let mut old = before.offers.iter();
            let same = old.find(|old| old.what.id() == offer.what.id());
            offer.picture = same.and_then(|old| old.picture.clone());
        }
        self.choice = match (before.chosen(), before.choice) {
            (Some(chosen), _) => {
                let mut now = self.offers.iter();
                let place = now.position(|now| chosen.is_still(&now.what) && !now.what.minimized());
                place.map_or(Choice::Gone, Choice::Made)
            }
            (None, Choice::Gone) => Choice::Gone,
            (None, _) => self.choice,
        };
        self
    }

    fn chosen(&self) -> Option<&What> {
        match self.choice {
            Choice::Made(place) => self.offers.get(place).map(|offer| &offer.what),
            Choice::Nothing | Choice::Gone => None,
        }
    }

    /// What was chosen, as it is called now, to share it. None when it is gone
    /// since: then the list says so and is out of date.
    pub fn confirm(&mut self, recent: &mut Recent) -> Option<What> {
        let chosen = self.chosen()?;
        let mut now = (self.origin.all)().into_iter();
        let now = now.find(|now| chosen.is_still(now) && !now.minimized());
        match &now {
            Some(what) => recent.remember(what),
            None => self.choice = Choice::Gone,
        }
        now
    }

    /// Takes the pictures that are there. Some when nothing can be shared.
    pub fn take_news(&mut self, ctx: &Context) -> Option<SharingGap> {
        while let Ok(news) = self.news.try_recv() {
            let (place, frame) = match news {
                News::Picture(place, frame) => (place, frame),
                News::Gap(gap) => return Some(gap),
            };
            let size = [frame.width as usize, frame.height as usize];
            let image = ColorImage::from_rgba_unmultiplied(size, &frame.data);
            if let Some(offer) = self.offers.get_mut(place) {
                let texture = ctx.load_texture("to share", image, TextureOptions::LINEAR);
                offer.picture = Some(texture);
            }
        }
        None
    }
}

/// Made-up lists. Nobody looks at this computer for them, however often they
/// are asked.
#[cfg(any(test, debug_assertions))]
impl List {
    fn of(all: fn() -> Vec<What>, pictures: Vec<VideoFrame>) -> Self {
        let (tx, news) = unbounded_channel();
        for (place, picture) in pictures.into_iter().enumerate() {
            let _ = tx.send(News::Picture(place, picture));
        }
        Self::new(Origin { all, gap: || None }, news, &Recent::default())
    }

    /// The first things in it look like this.
    pub fn made_up(pictures: Vec<VideoFrame>) -> Self {
        Self::of(What::made_up, pictures)
    }

    pub fn empty() -> Self {
        Self::of(Vec::new, vec![])
    }

    /// The generated pictures that can really be shared without a screen.
    #[cfg(test)]
    pub fn patterns() -> Self {
        Self::of(What::patterns, vec![])
    }

    /// Leaves out everything else, for something that must not click on it.
    /// Returns how many there are.
    #[allow(dead_code)]
    pub fn keep(&mut self, mut wanted: impl FnMut(&What) -> bool) -> usize {
        self.offers.retain(|offer| wanted(&offer.what));
        self.choice = Choice::Nothing;
        self.offers.len()
    }

    /// As if this had been clicked.
    pub fn choose(&mut self, name: &str) {
        let place = self.offers.iter().position(|it| it.what.name() == name);
        self.choice = Choice::Made(place.expect("nothing of this name"));
    }

    /// Somebody still finds out about it.
    #[cfg(test)]
    pub fn with_finder() -> (Self, Finder) {
        let (tx, news) = unbounded_channel();
        let list = Self::patterns();
        (Self { news, ..list }, Finder(tx))
    }
}

/// Stands for what finds out about a list.
#[cfg(test)]
pub struct Finder(UnboundedSender<News>);

#[cfg(test)]
impl Finder {
    pub fn finds(&self, gap: SharingGap) {
        assert!(self.0.send(News::Gap(gap)).is_ok());
    }

    /// Nobody waits for it any more.
    pub fn stopped(&self) -> bool {
        self.0.is_closed()
    }
}

/// For the machine that holds it. Pictures make no difference.
impl PartialEq for List {
    fn eq(&self, other: &Self) -> bool {
        let all = |list: &Self| -> Vec<_> {
            let offers = list.offers.iter();
            offers.map(|offer| offer.what.clone()).collect()
        };
        self.choice == other.choice && all(self) == all(other)
    }
}

/// Without the titles of anybody's windows, which must not end up in a log.
impl std::fmt::Debug for List {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("List")
            .field("offers", &self.offers.len())
            .field("choice", &self.choice)
            .finish_non_exhaustive()
    }
}

/// Tells what takes a moment, for as long as the list is there. Where nothing
/// can be shared, no picture of it is made.
fn find_out(
    gap: Option<SharingGap>,
    all: &[What],
    still: impl Fn(&What) -> Option<VideoFrame>,
    news: &UnboundedSender<News>,
    wake: impl Fn(),
) {
    let tell = |what| {
        if news.send(what).is_ok() {
            wake();
        }
    };
    if let Some(gap) = gap {
        return tell(News::Gap(gap));
    }
    for (place, what) in all.iter().enumerate() {
        if news.is_closed() {
            return;
        }
        if let Some(picture) = still(what) {
            tell(News::Picture(place, picture));
        }
    }
}

/// Somebody comes back from another window, and may have opened or closed
/// something there. Look again then.
pub fn came_back(ctx: &Context) -> bool {
    ctx.input(|input| {
        let mut events = input.events.iter();
        events.any(|event| matches!(event, Event::WindowFocused(true)))
    })
}

/// Whoever paused has to know that another choice ends the pause.
pub const ENDS_A_PAUSE: &str = "Your screen is paused. What you share next is shown right away.";

/// What the picker says.
#[derive(Debug, PartialEq)]
pub struct Words {
    title: &'static str,
    subtitle: String,
    /// On the button that shares it.
    confirm: &'static str,
}

impl Words {
    /// Nothing is shared yet. The sentence says who will see it.
    pub fn first(sentence: impl Into<String>) -> Self {
        Self {
            title: "Share your screen",
            subtitle: sentence.into(),
            confirm: "Start sharing",
        }
    }

    /// Something is shared now.
    pub fn instead(sentence: impl Into<String>) -> Self {
        Self {
            title: "Share something else",
            subtitle: sentence.into(),
            confirm: "Share this instead",
        }
    }

    /// Nobody sees it but the user. The sentence says more about the recording.
    pub fn recording(sentence: impl Into<String>) -> Self {
        Self {
            title: "Record your screen",
            subtitle: sentence.into(),
            confirm: "Start recording",
        }
    }
}

/// What somebody did in the picker.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ask {
    Close,
    /// Look again what there is.
    Again,
    /// Share what was chosen, see [`List::confirm`].
    Share,
}

/// The picker over whatever the page shows. Nobody has looked yet without a
/// `list`. What was chosen is on its way while it is `opening`. `options` says
/// how it is shared, beside the buttons.
pub fn show(
    ctx: &Context,
    pal: &Palette,
    words: &Words,
    mut list: Option<&mut List>,
    opening: bool,
    options: impl FnOnce(&mut Ui),
) -> Option<Ask> {
    let sheet = Sheet::new("share picker", words.title)
        .subtitle(&words.subtitle)
        .width(720.0);
    let sheet = sheet.show(ctx, pal, |ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        // Only the tiles scroll, so what stands around them never does.
        let key = ui.id().with("around the tiles");
        let around: f32 = ui.data(|data| data.get_temp(key)).unwrap_or(0.0);
        let most = (sheet_room(ctx) - around).max(180.0);
        let (tap, tall) = match &list {
            Some(list) => tiles(ui, pal, list, opening, most),
            None => (None, 0.0),
        };
        if let (Some(list), Some(Tap::Choose(place) | Tap::Share(place))) = (&mut list, tap) {
            list.choice = Choice::Made(place);
            ctx.request_repaint();
        }
        let choice = list.as_ref().map_or(Choice::Nothing, |list| list.choice);
        if choice == Choice::Gone {
            ui.add_space(12.0);
            note(ui, pal, Tone::Error, CHANGED);
        }
        ui.add_space(16.0);
        hairline(ui, pal);
        let actions = Actions::new(words.confirm)
            .enabled(matches!(choice, Choice::Made(_)))
            .busy(opening)
            .next(matches!(tap, Some(Tap::Choose(_))) && by_keyboard(ctx))
            .leading(|ui| {
                ui.add_enabled_ui(!opening, options);
            });
        let answer = actions.show(ui, pal);
        let rest = ui.min_rect().height() - tall;
        if (rest - around).abs() > 0.5 {
            ui.data_mut(|data| data.insert_temp(key, rest));
            ctx.request_discard("Clarity: the picker has other words around the tiles");
            ctx.request_repaint();
        }
        match (tap, answer) {
            (Some(Tap::Share(_)), _) | (_, Some(ui::Choice::Confirm)) => Some(Ask::Share),
            (_, Some(ui::Choice::Cancel)) => Some(Ask::Close),
            (Some(Tap::Again), _) => Some(Ask::Again),
            _ => None,
        }
    });
    sheet.dismissed.then_some(Ask::Close).or(sheet.inner)
}

const CHANGED: &str = "What you chose is gone or has changed. Choose again.";
const SPACE: f32 = 12.0;
/// The name of a group of tiles, with the space below it.
const TITLE: f32 = 32.0;

#[derive(Clone, Copy)]
enum Tap {
    Choose(usize),
    /// A second click right after the first.
    Share(usize),
    Again,
}

/// Everything there is to choose from, in a part of the sheet that scrolls.
/// Returns how high it is, too.
fn tiles(ui: &mut Ui, pal: &Palette, list: &List, opening: bool, most: f32) -> (Option<Tap>, f32) {
    let room = ui.available_rect_before_wrap();
    // The scroll bar stands beside the tiles, in the margin of the sheet.
    let wider = room.with_max_x(room.right() + 12.0);
    let mut inside = ui.new_child(UiBuilder::new().max_rect(wider));
    let tap = egui::ScrollArea::vertical()
        .id_salt("share picker tiles")
        .auto_shrink([false, true])
        .max_height(most)
        .show(&mut inside, |ui| {
            ui.set_max_width(room.width());
            groups(ui, pal, list, opening, most)
        })
        .inner;
    let used = room.with_max_y(inside.min_rect().bottom());
    ui.allocate_rect(used, Sense::hover());
    (tap, used.height())
}

/// The pictures are large where all of them fit into `most`. Otherwise more of
/// them are in sight, with their names, before anybody scrolls.
fn groups(ui: &mut Ui, pal: &Palette, list: &List, opening: bool, most: f32) -> Option<Tap> {
    let all = list.offers.iter().enumerate();
    let (windows, screens): (Vec<_>, Vec<_>) = all.partition(|(_, it)| it.what.is_window());
    let whole = ui.available_width();
    let width = |columns: usize| (whole + SPACE) / columns as f32 - SPACE;
    let height = |offers: &[_], columns: usize| match offers.len().div_ceil(columns) {
        0 => 0.0,
        rows => TITLE + rows as f32 * (PictureTile::height(width(columns)) + SPACE),
    };
    let large = [screens.len().clamp(2, 3), 3];
    let fits = height(&screens, large[0]) + height(&windows, large[1]) - SPACE <= most;
    let [of_screens, of_windows] = if fits { large } else { [4, 4] };
    let mut tap = None;
    let mut grid = |ui: &mut Ui, offers: &[(usize, &Offer)], columns: usize| {
        let width = width(columns);
        for (i, line) in offers.chunks(columns).enumerate() {
            if i > 0 {
                ui.add_space(SPACE);
            }
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = SPACE;
                for &(place, offer) in line {
                    let chosen = list.choice == Choice::Made(place);
                    let tile = tile(ui, pal, offer, (chosen, opening), width);
                    if tile.double_clicked() {
                        tap = Some(Tap::Share(place));
                    } else if tile.clicked() {
                        tap = Some(Tap::Choose(place));
                    }
                }
            });
        }
    };
    let words = match (screens.is_empty(), windows.is_empty()) {
        (true, true) => "Nothing to share. Open a window, then look again.",
        (true, false) => "No screens",
        (false, _) => "Screens",
    };
    let mut again = false;
    title(ui, pal, words, |ui| {
        let look = IconButton::new(Icon::Refresh, "Look again").size(28.0);
        again = look.enabled(!opening).show(ui, pal).clicked();
    });
    grid(ui, &screens, of_screens);
    if !windows.is_empty() {
        ui.add_space(SPACE);
        title(ui, pal, "Windows", |_| {});
        grid(ui, &windows, of_windows);
    }
    again.then_some(Tap::Again).or(tap)
}

/// The name of a group of tiles, with something at the end of its line.
fn title(ui: &mut Ui, pal: &Palette, words: &str, trailing: impl FnOnce(&mut Ui)) {
    const BELOW: f32 = 4.0;
    let size = vec2(ui.available_width(), TITLE - BELOW);
    let (line, _) = ui.allocate_exact_size(size, Sense::hover());
    ends(ui, line, |ui| field_label(ui, pal, words), trailing);
    ui.add_space(BELOW);
}

fn tile(
    ui: &mut Ui,
    pal: &Palette,
    offer: &Offer,
    (chosen, opening): (bool, bool),
    width: f32,
) -> egui::Response {
    let what = &offer.what;
    let icon = match what.is_window() {
        true => Icon::Window,
        false => Icon::Monitor,
    };
    let caption = match chosen && opening {
        true if cfg!(windows) => "Waiting for the picture…".to_owned(),
        true => "Choose it in the window that opened.".to_owned(),
        false => what.caption(),
    };
    keyed(ui, what.id(), |ui| {
        PictureTile::new(icon, what.name())
            .caption(&caption)
            .picture(offer.picture.as_ref())
            .tag(offer.recent.then_some("Recent"))
            .selected(chosen)
            .busy(chosen && opening)
            .enabled(chosen || !opening && !what.minimized())
            .show(ui, pal, width)
    })
}

/// Instead of the picker, on a computer that can't share anything. True when
/// it was read.
pub fn missing(ctx: &Context, pal: &Palette, gap: &Gap) -> bool {
    let [why, help] = gap.words();
    let sheet = Sheet::new("share picker", UNAVAILABLE);
    let sheet = sheet.show(ctx, pal, |ui| {
        ui.spacing_mut().item_spacing.y = 8.0;
        sheet_text(ui, pal, why);
        sheet_text(ui, pal, help);
        ui.add_space(8.0);
        let close = Actions::new("Close").without_cancel();
        close.show(ui, pal).is_some()
    });
    sheet.dismissed || sheet.inner
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::testing::Bench;
    use clarity_client::SharingPart;
    use egui::{Key, Vec2};
    use std::cell::RefCell;

    const NORMAL: Vec2 = vec2(1280.0, 800.0);
    const PATTERN: &str = "Test pattern, 1920 × 1080";
    const SQUARE: &str = "Square test pattern, 720 × 720";
    const SHARE: &str = "Start sharing";

    /// An open picker, and what was asked of it.
    struct Open {
        list: List,
        opening: bool,
        asked: Vec<Ask>,
    }

    fn bench(size: Vec2, list: List) -> Bench<Open> {
        let open = Open {
            list,
            opening: false,
            asked: vec![],
        };
        let mut bench = Bench::sized(size, open, |ui, open| {
            let words = Words::first("Only people you let in can watch.");
            let ctx = ui.ctx().clone();
            open.list.take_news(&ctx);
            let pal = Palette::clarity();
            let list = Some(&mut open.list);
            let options = |ui: &mut Ui| {
                note(ui, &pal, Tone::Info, "No sound.");
            };
            open.asked
                .extend(show(&ctx, &pal, &words, list, open.opening, options));
        });
        bench.step(vec![]);
        bench
    }

    fn chosen(bench: &Bench<Open>) -> Option<&str> {
        bench.state.list.chosen().map(What::name)
    }

    fn frame(width: u32, height: u32) -> VideoFrame {
        VideoFrame {
            width,
            height,
            data: vec![255; (4 * width * height) as usize].into(),
        }
    }

    #[test]
    fn a_click_only_chooses_and_the_button_shares() {
        let mut bench = bench(NORMAL, List::patterns());
        assert!(!bench.get(SHARE).enabled, "nothing is chosen yet");
        for (tile, name) in [(PATTERN, "Test pattern"), (SQUARE, "Square test pattern")] {
            bench.click(tile);
            assert_eq!(chosen(&bench), Some(name));
            bench.step(vec![]);
            assert_eq!(bench.get(tile).on, Some(true));
            assert!(bench.state.asked.is_empty(), "nobody sees it yet");
        }
        assert_eq!(bench.get(PATTERN).on, Some(false), "one at a time");
        bench.wait(1.0);
        bench.click(SHARE);
        assert_eq!(bench.state.asked, [Ask::Share]);
    }

    #[test]
    fn whoever_is_sure_clicks_twice() {
        let mut bench = bench(NORMAL, List::patterns());
        let at = bench.get(SQUARE).rect.center();
        bench.click_at(at);
        bench.click_at(at);
        assert_eq!(bench.state.asked, [Ask::Share]);
        assert_eq!(chosen(&bench), Some("Square test pattern"));
        // Two clicks on two things are two choices.
        bench.wait(1.0);
        bench.state.asked.clear();
        bench.click(PATTERN);
        bench.click(SQUARE);
        assert!(bench.state.asked.is_empty());
    }

    #[test]
    fn the_keyboard_goes_from_the_choice_on_to_the_button() {
        for key in [Key::Enter, Key::Space] {
            let mut bench = bench(NORMAL, List::patterns());
            assert_eq!(bench.focused(), PATTERN, "the first of them");
            bench.key(Key::ArrowRight);
            assert_eq!(bench.focused(), SQUARE);
            bench.key(key);
            assert_eq!(chosen(&bench), Some("Square test pattern"));
            assert_eq!(bench.focused(), SHARE);
            assert!(bench.state.asked.is_empty());
            bench.key(Key::Enter);
            assert_eq!(bench.state.asked, [Ask::Share]);
            bench.assert_no_id_clash();
        }
    }

    #[test]
    fn while_something_opens_nothing_else_can_be_chosen_but_everything_can_be_given_up() {
        let mut bench = bench(NORMAL, List::patterns());
        bench.click(PATTERN);
        bench.state.opening = true;
        bench.step(vec![]);
        let tile = |seen: &&crate::ui::testing::Seen| seen.name.starts_with("Test pattern, ");
        let opening = bench.seen().find(tile).expect("it is still there");
        assert!(opening.busy && !opening.enabled);
        for name in [SQUARE, "Look again", SHARE] {
            assert!(!bench.get(name).enabled, "{name}");
        }
        bench.click(SQUARE);
        assert_eq!(chosen(&bench), Some("Test pattern"));
        assert!(bench.state.asked.is_empty());
        bench.click("Cancel");
        bench.key(Key::Escape);
        bench.step(vec![]);
        assert_eq!(bench.state.asked, [Ask::Close, Ask::Close]);
    }

    #[test]
    fn demo_window_and_display_are_available_in_the_platform_picker() {
        let mut list = List::made_up(vec![]);
        for name in [DEMO_WINDOW, DEMO_DISPLAY] {
            list.choose(name);
            assert_eq!(list.chosen().map(What::name), Some(name));
        }
    }

    #[test]
    fn the_only_thing_there_is_needs_no_choice() {
        let one = || vec![What::patterns().remove(0)];
        let mut bench = bench(NORMAL, List::of(one, vec![]));
        assert_eq!(chosen(&bench), Some("Test pattern"));
        bench.click(SHARE);
        assert_eq!(bench.state.asked, [Ask::Share]);
        assert_eq!(List::empty().chosen(), None);
    }

    #[cfg(windows)]
    #[test]
    fn the_pictures_are_large_where_all_of_them_fit() {
        let widest = |list: List| {
            let bench = bench(NORMAL, list);
            let tiles = bench.seen().filter(|seen| seen.on.is_some());
            tiles.map(|tile| tile.rect.width()).fold(0.0, f32::max)
        };
        assert!(widest(List::patterns()) > 300.0);
        assert!(
            widest(List::made_up(vec![])) < 200.0,
            "two screens and four windows"
        );
    }

    /// Which pictures the worker of a list makes, and what it tells. The picker
    /// closes with the picture of this number.
    fn found_out(gap: Option<SharingGap>, last: usize) -> (Vec<String>, Vec<News>) {
        let (tx, news) = unbounded_channel();
        let (open, made) = (RefCell::new(Some(news)), RefCell::new(vec![]));
        let still = |what: &What| {
            made.borrow_mut().push(what.name().to_owned());
            if made.borrow().len() == last {
                open.take();
            }
            Some(frame(4, 2))
        };
        find_out(gap, &What::patterns(), still, &tx, || {});
        let told = open.take().map(|mut news| {
            let next = || news.try_recv().ok();
            std::iter::from_fn(next).collect()
        });
        (made.into_inner(), told.unwrap_or_default())
    }

    #[test]
    fn pictures_are_made_where_sharing_works_and_until_the_picker_closes() {
        let (made, told) = found_out(None, 3);
        assert_eq!(made, ["Test pattern", "Square test pattern"]);
        assert!(matches!(
            told[..],
            [News::Picture(0, _), News::Picture(1, _)]
        ));
        let blocked = SharingGap::Blocked(SharingPart::Capture, "d3d11");
        let (made, told) = found_out(Some(blocked.clone()), 3);
        assert!(made.is_empty(), "nobody could share it");
        assert!(matches!(&told[..], [News::Gap(gap)] if *gap == blocked));
        let (made, _) = found_out(None, 1);
        assert_eq!(made, ["Test pattern"], "the picker has closed");
    }

    #[test]
    fn a_picture_belongs_to_the_same_thing_after_another_look() {
        let ctx = Context::default();
        // The second one has a picture, and something that is gone by now had one.
        let (maker, news) = unbounded_channel();
        let origin = Origin {
            all: What::patterns,
            gap: || None,
        };
        let mut list = List::new(origin, news, &Recent::default());
        let _ = maker.send(News::Picture(1, frame(4, 2)));
        let _ = maker.send(News::Picture(7, frame(4, 2)));
        assert_eq!(list.take_news(&ctx), None);
        let has = |list: &List| -> Vec<_> {
            let offers = list.offers.iter();
            let one = offers.map(|it| (it.what.name().to_owned(), it.picture.is_some()));
            one.collect()
        };
        let expected = [
            ("Test pattern".to_owned(), false),
            ("Square test pattern".to_owned(), true),
        ];
        assert_eq!(has(&list), expected);
        // The next list has another order and nothing to show yet.
        let turned = || What::patterns().into_iter().rev().collect();
        let mut expected = expected.to_vec();
        expected.reverse();
        assert_eq!(has(&List::of(turned, vec![]).after(&list)), expected);
    }

    #[test]
    fn what_was_shared_last_comes_first_and_says_so() {
        let names = |recent: &Recent| -> Vec<_> {
            let origin = Origin {
                all: What::patterns,
                gap: || None,
            };
            let list = List::new(origin, unbounded_channel().1, recent);
            let offers = list.offers.iter();
            offers
                .map(|it| (it.what.name().to_owned(), it.recent))
                .collect()
        };
        let mut recent = Recent::default();
        assert!(names(&recent).iter().all(|(_, recent)| !recent));
        let mut list = List::patterns();
        assert_eq!(list.confirm(&mut recent), None, "nothing is chosen");
        list.choose("Square test pattern");
        let shared = list.confirm(&mut recent);
        assert_eq!(shared.as_ref().map(What::name), Some("Square test pattern"));
        let expected = [
            ("Square test pattern".to_owned(), true),
            ("Test pattern".to_owned(), false),
        ];
        assert_eq!(names(&recent), expected);
        for _ in 0..3 {
            list.choose("Test pattern");
            list.confirm(&mut recent);
        }
        assert_eq!(recent.0.len(), 2, "each of them once");
    }

    /// Windows of the same number, as Windows gives that of a closed one to the next.
    #[cfg(windows)]
    mod windows {
        use super::*;
        use egui::accesskit::Role;

        const SMALL: Vec2 = vec2(940.0, 600.0);

        fn window(name: &str, detail: &str) -> What {
            What::Captured(CaptureSource {
                target: CaptureTarget::Window(42),
                name: name.into(),
                detail: detail.into(),
            })
        }

        fn player() -> Vec<What> {
            vec![window("Track 7", "Player"), window("Other", "Other")]
        }

        /// The first thing was chosen, and then the computer has these.
        fn then(all: fn() -> Vec<What>) -> (List, List) {
            let mut before = List::of(player, vec![]);
            before.choose("Track 7");
            let after = List::of(all, vec![]).after(&before);
            before.origin.all = all;
            (before, after)
        }

        const GONE: [fn() -> Vec<What>; 4] = [
            Vec::new,
            || vec![window("Track 7", "Mail")],
            || vec![window("Track 7", "Player · minimized")],
            || vec![window("Track 7", "window")],
        ];

        #[test]
        fn a_window_whose_title_changed_is_shared_under_its_new_name() {
            let (mut before, after) = then(|| vec![window("Track 8", "Player")]);
            let now = Some(window("Track 8", "Player"));
            assert_eq!(after.chosen(), now.as_ref());
            assert_eq!(before.confirm(&mut Recent::default()), now);
        }

        #[test]
        fn a_choice_that_is_gone_is_not_shared_and_the_picker_says_so() {
            for all in GONE {
                let (mut before, after) = then(all);
                assert_eq!(after.choice, Choice::Gone);
                assert_eq!(before.confirm(&mut Recent::default()), None);
                assert_eq!(before.choice, Choice::Gone);
                assert_eq!(before.confirm(&mut Recent::default()), None);
                // Another look does not make it unsaid, and another choice does.
                let mut again = List::of(player, vec![]).after(&before);
                assert_eq!(again.choice, Choice::Gone);
                again.choose("Track 7");
                assert!(again.confirm(&mut Recent::default()).is_some());
            }
            let (_, after) = then(Vec::new);
            let mut bench = bench(NORMAL, List::of(What::made_up, vec![]).after(&after));
            assert!(bench.has(CHANGED));
            assert!(!bench.get(SHARE).enabled);
            bench.click("Display 2, 1920 × 1080 · 60 Hz");
            assert!(!bench.has(CHANGED));
            assert!(bench.get(SHARE).enabled);
        }

        #[test]
        fn a_minimized_window_comes_last_and_waits_until_it_is_open() {
            const MINIMIZED: &str = "packing-list.txt, Minimized. Open it first.";
            let mut bench = bench(NORMAL, List::made_up(vec![]));
            let tile = bench.get(MINIMIZED);
            assert!(!tile.enabled);
            let after = |other: &str| {
                let other = bench.get(other).rect;
                other.top() < tile.rect.top() || other.right() < tile.rect.left()
            };
            for other in ["Ridge loop | Trail maps, Browser", "Evening walk, Music"] {
                assert!(after(other), "{other} is before it");
            }
            bench.click(MINIMIZED);
            assert_eq!(chosen(&bench), None);
        }

        /// The names of the first windows were only to be seen after scrolling.
        #[test]
        fn the_smallest_window_shows_the_screens_and_the_first_windows_with_their_names() {
            let bench = bench(SMALL, List::made_up(vec![]));
            let texts = bench.texts();
            for expected in [
                "Display 1",
                "Display 2",
                "Ridge loop | Trail maps",
                "Browser",
            ] {
                let mut found = texts.iter().filter(|(text, ..)| text == expected);
                let (_, words, clip) = found.next().expect(expected);
                assert!(clip.contains_rect(*words), "{expected} is cut");
            }
            // The row below never scrolls away with them.
            for button in ["Cancel", SHARE] {
                let button = bench.get_as(Role::Button, button).rect;
                assert!(button.bottom() < SMALL.y);
                for (_, words, clip) in &texts {
                    assert!(
                        !words.intersect(*clip).intersects(button.shrink(8.0))
                            || button.contains(words.center())
                    );
                }
            }
        }
    }
}
