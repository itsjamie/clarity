//! What the room screen remembers about itself: its panel, where its picture is shown and the open
//! sheet. Pure state without drawing. The session machines are in `crate::host` and `crate::watch`.

use eframe::egui::{Rect, Vec2, vec2};

use crate::{
    placement::{Move, Placement},
    share_check::ShareCheck,
    state::Session,
};
#[cfg(any(test, debug_assertions))]
use {
    crate::share_check::Gap,
    clarity_client::{SharingGap, SharingPart},
};

/// The tabs of the right panel.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tab {
    #[default]
    Chat,
    People,
    /// Everything technical.
    Stats,
}

impl Tab {
    /// Those with something to show, in their order. A room that is over keeps what was written and
    /// measured there, and nobody is in it any more. Whoever never got in has none.
    pub fn of(session: &Session) -> &'static [Self] {
        let written = !session.messages().is_empty();
        match (session.can_chat(), written, session.measured()) {
            (true, ..) => &[Self::Chat, Self::People, Self::Stats],
            (false, true, true) => &[Self::Chat, Self::Stats],
            (false, true, false) => &[Self::Chat],
            (false, false, true) => &[Self::Stats],
            (false, false, false) => &[],
        }
    }
}

/// Where the right panel goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    /// Next to the stage, which gets narrower.
    Beside,
    /// Over the right side of the stage, never over its controls.
    Over,
}

impl Place {
    /// A panel would squeeze the picture in a window narrower than this.
    const ROOMY: f32 = 1100.0;

    /// `alone` when the picture has the window to itself.
    pub fn new(window: f32, alone: bool) -> Self {
        if alone || window < Self::ROOMY {
            Self::Over
        } else {
            Self::Beside
        }
    }
}

/// The right panel.
///
/// Beside the stage it starts open. Over the stage it starts closed, because there it covers what
/// people came to see. Each place keeps its own choice, so that a look at the chat in theatre does
/// not change the window it returns to.
///
/// - `toggle` opens or closes it where it is now.
/// - `close` closes it there: its close button, or Esc while it is over the stage.
/// - `select` picks a tab, which stays picked while the panel is closed.
/// - `keep_to` closes it everywhere when its tab has nothing to show any more, as after the end of
///   the room, and picks one that has. That one waits to be asked for.
/// - `toggle_chat` is for a Chat button beside a panel that may show another tab: it closes the
///   panel only when that shows the chat.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Panel {
    tab: Tab,
    beside: bool,
    over: bool,
}

impl Default for Panel {
    fn default() -> Self {
        Self {
            tab: Tab::Chat,
            beside: true,
            over: false,
        }
    }
}

impl Panel {
    pub fn tab(self) -> Tab {
        self.tab
    }

    pub fn shows(self, place: Place) -> bool {
        match place {
            Place::Beside => self.beside,
            Place::Over => self.over,
        }
    }

    fn set(&mut self, place: Place, open: bool) {
        match place {
            Place::Beside => self.beside = open,
            Place::Over => self.over = open,
        }
    }

    pub fn toggle(&mut self, place: Place) {
        self.set(place, !self.shows(place));
    }

    pub fn close(&mut self, place: Place) {
        self.set(place, false);
    }

    pub fn select(&mut self, tab: Tab) {
        self.tab = tab;
    }

    pub fn keep_to(&mut self, tabs: &[Tab]) {
        if let [tab, ..] = tabs
            && !tabs.contains(&self.tab)
        {
            *self = Self {
                tab: *tab,
                beside: false,
                over: false,
            };
        }
    }

    pub fn toggle_chat(&mut self, place: Place) {
        let open = !(self.shows(place) && self.tab == Tab::Chat);
        self.set(place, open);
        self.tab = Tab::Chat;
    }
}

/// Where the panel is while the picture has the window to itself: a card that people move out of
/// the way of what they want to see.
///
/// This is how far it is from the lower right corner, where it starts, so that it stays near its
/// corner when the window changes. A drag can go past the edge with the mouse, which then holds the
/// same point of the card on its way back. What is drawn is always whole.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Card(Vec2);

impl Card {
    const SIZE: Vec2 = vec2(300.0, 420.0);

    /// Its place in the `free` part of the window. It gets smaller only to fit in there.
    pub fn within(self, free: Rect) -> Rect {
        let size = Self::SIZE.min(free.size());
        Rect::from_min_size(free.max - self.kept_in(free) - size, size)
    }

    fn kept_in(self, free: Rect) -> Vec2 {
        let most = (free.size() - Self::SIZE).max(Vec2::ZERO);
        self.0.clamp(Vec2::ZERO, most)
    }

    pub fn drag(&mut self, by: Vec2) {
        self.0 -= by;
    }

    /// The mouse lets go. The next drag starts from what was drawn.
    pub fn let_go(&mut self, free: Rect) {
        self.0 = self.kept_in(free);
    }
}

/// The dialog of the room that is open. One at a time, and none after the room has ended.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Sheet {
    #[default]
    None,
    /// Who can join, how long the room lasts, and its ID.
    Details,
    /// Your own room, which stays open for a while.
    Leave,
    Close,
    /// Names the person, who may leave while it is open.
    Remove {
        peer_id: String,
        name: String,
    },
}

/// Where the keyboard goes once the control that it was on is gone. Taken by the control that this
/// names, or forgotten when that is not on the screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Focus {
    /// What to do next, as soon as the room offers something. Forgotten when the keyboard or the
    /// mouse is used for something else first.
    Step,
    Composer,
    /// The picture, back from a window of its own.
    Screen,
    /// The field for another name, which is there for nothing but typing.
    Name,
    /// The button that opens the panel.
    Opener,
    /// The first control among the people, after somebody was taken off that list.
    People,
    /// The same answer for whoever now has this place among the people who want in.
    Request {
        at: usize,
        admit: bool,
    },
}

/// How the last report export went: where the file is, or why there is none.
pub type Report = Result<String, String>;

/// A smaller picture for less data. Whoever sends the picture forgets the request with the
/// connection, so it is repeated on the next one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DataSaver {
    pub on: bool,
    /// What this connection was told. Every connection starts with the full picture.
    told: bool,
}

impl DataSaver {
    /// What to tell the connection now, if anything.
    pub fn news(&mut self, connected: bool) -> Option<bool> {
        self.told &= connected;
        let late = connected && self.told != self.on;
        self.told ^= late;
        late.then_some(self.on)
    }
}

/// Everything the room screen remembers between frames. A new session starts it over.
#[derive(Default)]
pub struct RoomUi {
    pub(crate) alerts: crate::notice::RoomAlerts,
    pub panel: Panel,
    pub card: Card,
    /// Where the picture is shown. Kept by [`Self::keep_place`].
    pub placement: Placement,
    pub sheet: Sheet,
    pub focus: Option<Focus>,
    /// Whether everyone at the door is listed when that are too many for the banner.
    pub all_requests: bool,
    /// The name this person goes by here, once they changed it for this room.
    pub name: Option<String>,
    pub name_draft: String,
    /// Whether the mouse points at things in the picture instead of zooming it.
    pub pointing: bool,
    /// For everyone when this app presents, and for this viewer alone when it watches.
    pub data_saver: DataSaver,
    pub report: Option<Report>,
    /// Whether this computer can share at all. The same for every session.
    pub check: ShareCheck,
    /// The control whose popup a screenshot wants open.
    pose: Option<&'static str>,
}

impl RoomUi {
    /// Forgets the last session.
    pub fn restart(&mut self) {
        *self = Self {
            check: std::mem::take(&mut self.check),
            ..Self::default()
        };
    }

    pub fn place(&mut self, step: Move) {
        self.placement = self.placement.after(step);
    }

    /// The picture is back on its page once nothing is `shared` any more. A pause or a lost
    /// connection is not the end. It has the window of the app to itself only while the room is
    /// `on_page`.
    pub fn keep_place(&mut self, shared: bool, on_page: bool) {
        let keeps = shared && (on_page || !self.placement.alone());
        if !keeps {
            self.place(Move::Back);
        }
    }

    /// Whether the popup of this control has to open for a screenshot.
    pub fn takes_pose(&mut self, control: &str) -> bool {
        self.pose.take_if(|pose| *pose == control).is_some()
    }

    /// Shows a part of the room for a screenshot. Returns whether `token` names one.
    ///
    /// `chat` `people` `stats` pick a tab and `panel` opens it over the stage. `details` `leave`
    /// `close` `remove` open a dialog, and `sound` `quality` `options` `name` the popup of that
    /// control.
    /// `requests` lists everyone who waits, `pointing` turns the pointer on, `theatre` `full`
    /// `own-window` move the picture, and `unavailable` finds that this computer cannot share.
    #[cfg(any(test, debug_assertions))]
    pub fn apply_scene(&mut self, token: &str) -> bool {
        match token {
            "chat" => self.panel.select(Tab::Chat),
            "people" => self.panel.select(Tab::People),
            "stats" | "diagnostics" => self.panel.select(Tab::Stats),
            "panel" => self.panel.over = true,
            "details" => self.sheet = Sheet::Details,
            "leave" => self.sheet = Sheet::Leave,
            "close" => self.sheet = Sheet::Close,
            "remove" => {
                self.sheet = Sheet::Remove {
                    peer_id: "v1".to_owned(),
                    name: "June Tan".to_owned(),
                }
            }
            "sound" => self.pose = Some("sound"),
            "quality" => self.pose = Some("quality"),
            "options" => self.pose = Some("options"),
            "name" => self.pose = Some("name"),
            "requests" => self.all_requests = true,
            "pointing" => self.pointing = true,
            "theatre" => self.placement = Placement::Theatre,
            "full" => self.placement = Placement::Full,
            "own-window" => self.placement = Placement::own_window(),
            "unavailable" => {
                let part = SharingGap::Missing(SharingPart::Capture, "d3d11screencapturesrc");
                self.check = ShareCheck::Unavailable(Gap::Part(part));
            }
            _ => return false,
        }
        true
    }

    /// Esc with the panel over the stage. Focus returns to the button that opened it.
    pub fn close_panel(&mut self) {
        self.panel.close(Place::Over);
        self.focus = Some(Focus::Opener);
    }

    /// Opens or closes the chat, for a button that stands for it alone.
    pub fn toggle_chat(&mut self, place: Place) {
        self.panel.toggle_chat(place);
        self.focus = self.panel.shows(place).then_some(Focus::Composer);
    }

    pub fn toggle_panel(&mut self, place: Place) {
        self.panel.toggle(place);
        self.focus =
            (self.panel.shows(place) && self.panel.tab() == Tab::Chat).then_some(Focus::Composer);
    }
}

/// What someone has typed into the message field.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Draft {
    Empty,
    Ready,
    /// This many characters over the limit. It stays in the field until it is shorter.
    TooLong(usize),
}

impl Draft {
    pub fn of(text: &str) -> Self {
        let length = text.trim().chars().count();
        match length.checked_sub(clarity_protocol::CHAT_MAX_TEXT_CHARACTERS) {
            _ if length == 0 => Self::Empty,
            None | Some(0) => Self::Ready,
            Some(over) => Self::TooLong(over),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::pos2;

    #[test]
    fn the_panel_covers_the_stage_only_where_it_would_squeeze_it() {
        assert_eq!(Place::new(1100.0, false), Place::Beside);
        assert_eq!(Place::new(1099.0, false), Place::Over);
        assert_eq!(Place::new(2560.0, true), Place::Over);
    }

    #[test]
    fn each_place_keeps_its_own_choice() {
        let mut panel = Panel::default();
        assert!(panel.shows(Place::Beside));
        assert!(!panel.shows(Place::Over));
        panel.toggle(Place::Over);
        panel.close(Place::Beside);
        assert!(!panel.shows(Place::Beside));
        assert!(panel.shows(Place::Over));
        panel.close(Place::Over);
        panel.toggle(Place::Beside);
        assert_eq!(panel, Panel::default());
    }

    #[test]
    fn a_tab_with_nothing_left_closes_the_panel_and_leaves_one_that_has() {
        let live = [Tab::Chat, Tab::People, Tab::Stats];
        for (open, tabs, then, stays) in [
            (Tab::People, &live[..], Tab::People, true),
            (Tab::People, &[], Tab::People, true),
            (Tab::Chat, &[Tab::Chat, Tab::Stats], Tab::Chat, true),
            (Tab::Stats, &[Tab::Chat, Tab::Stats], Tab::Stats, true),
            (Tab::People, &[Tab::Chat, Tab::Stats], Tab::Chat, false),
            (Tab::Chat, &[Tab::Stats], Tab::Stats, false),
        ] {
            let mut panel = Panel::default();
            panel.toggle(Place::Over);
            panel.select(open);
            panel.keep_to(tabs);
            assert_eq!(panel.tab(), then, "{open:?} of {tabs:?}");
            for place in [Place::Beside, Place::Over] {
                assert_eq!(panel.shows(place), stays, "{open:?} of {tabs:?}");
            }
            panel.toggle(Place::Beside);
            panel.keep_to(tabs);
            assert_eq!(panel.shows(Place::Beside), !stays, "it stays as asked for");
        }
    }

    #[test]
    fn a_tab_stays_picked_while_the_panel_is_closed() {
        let mut panel = Panel::default();
        panel.select(Tab::Stats);
        panel.toggle(Place::Beside);
        assert_eq!(panel.tab(), Tab::Stats);
    }

    #[test]
    fn the_chat_button_closes_only_the_chat() {
        let mut panel = Panel::default();
        panel.toggle_chat(Place::Over);
        assert!(panel.shows(Place::Over));
        panel.select(Tab::People);
        panel.toggle_chat(Place::Over);
        assert!(panel.shows(Place::Over));
        assert_eq!(panel.tab(), Tab::Chat);
        panel.toggle_chat(Place::Over);
        assert!(!panel.shows(Place::Over));
    }

    #[test]
    fn the_card_follows_the_mouse_and_is_always_whole() {
        let free = Rect::from_min_max(pos2(12.0, 56.0), pos2(1268.0, 736.0));
        let mut card = Card::default();
        let start = card.within(free);
        assert_eq!(start.max, free.max, "it starts in the corner");
        assert_eq!(start.size(), Card::SIZE);
        card.drag(vec2(-100.0, -50.0));
        assert_eq!(card.within(free), start.translate(vec2(-100.0, -50.0)));
        // Past the edge and back, and the mouse still holds the same point.
        card.drag(vec2(-3000.0, -3000.0));
        assert_eq!(card.within(free).min, free.min);
        card.drag(vec2(3000.0, 3000.0));
        assert_eq!(card.within(free), start.translate(vec2(-100.0, -50.0)));
        // Once it is let go of there, the next drag moves it at once.
        card.drag(vec2(-3000.0, -3000.0));
        card.let_go(free);
        card.drag(vec2(10.0, 0.0));
        assert_eq!(card.within(free).min, free.min + vec2(10.0, 0.0));
    }

    #[test]
    fn the_card_stays_near_its_corner_when_the_window_changes() {
        let big = Rect::from_min_size(pos2(12.0, 56.0), vec2(1800.0, 900.0));
        let mut card = Card::default();
        card.drag(vec2(-400.0, -200.0));
        card.let_go(big);
        assert_eq!(card.within(big).max, big.max - vec2(400.0, 200.0));
        let small = Rect::from_min_size(big.min, vec2(600.0, 500.0));
        assert_eq!(card.within(small).min, small.min, "it fits in there");
        assert_eq!(card.within(small).size(), Card::SIZE);
        let low = Rect::from_min_size(big.min, vec2(280.0, 300.0));
        assert_eq!(card.within(low), low, "smaller, because nothing else fits");
        assert_eq!(card.within(big).max, big.max - vec2(400.0, 200.0));
    }

    #[test]
    fn a_picture_keeps_its_place_until_the_share_or_the_page_is_left() {
        let window = Placement::own_window();
        for (place, shared, on_page, then) in [
            (Placement::Theatre, true, true, Placement::Theatre),
            (Placement::Full, true, true, Placement::Full),
            (window, true, true, window),
            (Placement::Theatre, true, false, Placement::Stage),
            (Placement::Full, true, false, Placement::Stage),
            (window, true, false, window),
            (Placement::Theatre, false, true, Placement::Stage),
            (Placement::Full, false, true, Placement::Stage),
            (window, false, true, Placement::Stage),
        ] {
            let mut room = RoomUi {
                placement: place,
                ..Default::default()
            };
            room.keep_place(shared, on_page);
            assert_eq!(room.placement, then, "{place:?}, {shared}, {on_page}");
        }
    }

    #[test]
    fn data_saver_is_repeated_on_every_new_connection() {
        let mut saver = DataSaver::default();
        assert_eq!(saver.news(true), None, "the full picture is what it gets");
        saver.on = true;
        assert_eq!(saver.news(false), None, "nobody to tell yet");
        assert_eq!(saver.news(true), Some(true));
        assert_eq!(saver.news(true), None, "told once");
        assert_eq!(saver.news(false), None);
        assert_eq!(saver.news(true), Some(true), "a new connection");
        saver.on = false;
        assert_eq!(saver.news(true), Some(false));
        assert_eq!(saver.news(true), None);
    }

    #[test]
    fn a_new_session_starts_over() {
        let mut room = RoomUi {
            name: Some("Ada".into()),
            pointing: true,
            ..Default::default()
        };
        room.panel.select(Tab::Stats);
        room.place(Move::Theatre);
        room.check = ShareCheck::Ready;
        room.restart();
        assert!(matches!(room.check, ShareCheck::Ready), "same computer");
        assert_eq!(room.panel, Panel::default());
        assert_eq!(room.name, None);
        assert!(!room.pointing);
        assert_eq!(room.placement, Placement::Stage);
    }

    #[test]
    fn opening_the_chat_moves_focus_there_and_closing_it_gives_it_back() {
        let mut room = RoomUi::default();
        room.toggle_chat(Place::Over);
        assert_eq!(room.focus, Some(Focus::Composer));
        room.close_panel();
        assert_eq!(room.focus, Some(Focus::Opener));
        assert!(!room.panel.shows(Place::Over));
        room.panel.select(Tab::People);
        room.toggle_panel(Place::Over);
        assert_eq!(room.focus, None, "people have nothing to type");
    }

    #[test]
    fn a_draft_counts_what_would_be_sent() {
        let limit = clarity_protocol::CHAT_MAX_TEXT_CHARACTERS;
        assert_eq!(Draft::of("  \n"), Draft::Empty);
        assert_eq!(Draft::of(" hi "), Draft::Ready);
        assert_eq!(Draft::of(&"é".repeat(limit)), Draft::Ready);
        assert_eq!(Draft::of(&"é".repeat(limit + 3)), Draft::TooLong(3));
        assert_eq!(Draft::of(&format!("{}  ", "x".repeat(limit))), Draft::Ready);
    }
}
