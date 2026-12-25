//! The search: where you were, what is new, and everything the app can open
//! or do, found by its name. Ctrl+K opens it over any screen.
//!
//! A pasted link or code is the only result then. Nothing happens before it is
//! picked, and even then an invitation is only shown for review, because
//! joining tells the group about you.

use std::cmp::Reverse;

use clarity_protocol::{DirectState, links::AppLink};
use egui::{Event, Frame, Key, Margin, Ui, vec2};

use crate::chrome::room_state;
use crate::friends::request_words;
use crate::groups::{CallAct, Groups, Pane, Place};
use crate::home_sidebar::presence_of;
use crate::icons::Icon;
use crate::names::Names;
use crate::pasted::{Pasted, is_secret, origin, told_apart};
use crate::state::{AppState, Overlay, Screen, Session, SettingsSection};
use crate::theme::Palette;
use crate::ui::{
    Badge, Button, NavRow, Presence, Sheet, finder_field, finder_results, hairline, place, plain,
    section, strong, submitted, text, wrapped,
};

/// How many places the search offers before anything is typed.
const RECENT: usize = 5;
const UNREAD: usize = 6;

/// What picking a row does. It can hold the key of a room, so it has no
/// `Debug`.
#[derive(Clone)]
enum Pick {
    Cancel,
    Go(Screen),
    Settings(SettingsSection),
    Create,
    /// The dialog that takes a link or a code.
    Join,
    AddGroup,
    AddFriend,
    Group(String),
    Channel(String, String),
    Direct(String),
    /// Join a voice channel, or show it while in it.
    Voice(String, String),
    OpenCall,
    Call(CallAct),
    /// Join a room by its viewer URL.
    Room(String),
    Pasted(Pasted),
    Quit,
}

/// What a row stands for. The list is sorted anew whenever something happens,
/// so a place in it names nothing.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum RowId {
    /// By its words, which are the same all the time.
    Action(&'static str),
    Group(String),
    /// A group and its text or voice channel.
    Channel(String, String),
    /// By friend code, with or without a direct message.
    Person(String),
    Room(String),
    /// Whatever was pasted.
    Pasted,
}

/// Where a row belongs while nothing is typed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    /// Under Recent or Unread, if it is either.
    Place,
    /// Always under Actions.
    Action,
    /// Shows only when it is searched for.
    Hidden,
}

#[derive(Clone, Copy)]
enum Lead {
    Icon(Icon),
    /// Something goes on there right now.
    Live(Icon),
    Person(Presence),
}

struct Entry {
    id: RowId,
    kind: Kind,
    lead: Lead,
    label: String,
    /// Says which of several it is, or what it is.
    context: String,
    /// Its shortcut, which shows in place of the context.
    keys: String,
    badge: Badge,
    pick: Pick,
}

impl Entry {
    fn new(id: RowId, lead: Lead, label: impl Into<String>, pick: Pick) -> Self {
        Self {
            id,
            kind: Kind::Place,
            lead,
            label: label.into(),
            context: String::new(),
            keys: String::new(),
            badge: Badge::None,
            pick,
        }
    }

    fn action(icon: Icon, label: &'static str, pick: Pick) -> Self {
        Self {
            kind: Kind::Action,
            ..Self::new(RowId::Action(label), Lead::Icon(icon), label, pick)
        }
    }

    fn context(mut self, context: impl Into<String>) -> Self {
        self.context = context.into();
        self
    }

    fn keys(mut self, keys: &str) -> Self {
        self.keys = format!("{} {keys}", crate::theme::mod_key());
        self
    }

    fn hidden(mut self) -> Self {
        self.kind = Kind::Hidden;
        self
    }

    fn badge(mut self, badge: Badge) -> Self {
        self.badge = badge;
        self
    }
}

/// How well a row fits what was typed, the best first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Fit {
    /// It is the whole label.
    Whole,
    /// The label starts with it.
    Start,
    /// A word of the label starts with it.
    Word,
    /// The label has it somewhere.
    Inside,
    /// Each word starts one in the label or the context: "lounge weekend".
    Words,
    /// The label has its letters in this order. That is a guess.
    Letters,
}

/// Small letters without accents, so that "kovacs" finds Kovács.
fn fold(text: &str) -> String {
    let letter = |c: char| match c {
        'à'..='å' | 'ā' | 'ă' | 'ą' => 'a',
        'ç' | 'ć' | 'č' => 'c',
        'ď' | 'đ' => 'd',
        'è'..='ë' | 'ē' | 'ė' | 'ę' | 'ě' => 'e',
        'ğ' | 'ģ' => 'g',
        'ì'..='ï' | 'ī' | 'į' | 'ı' => 'i',
        'ł' | 'ļ' | 'ľ' => 'l',
        'ñ' | 'ń' | 'ņ' | 'ň' => 'n',
        'ò'..='ö' | 'ø' | 'ō' | 'ő' => 'o',
        'ř' => 'r',
        'ś' | 'ş' | 'š' | 'ș' => 's',
        'ť' | 'ţ' | 'ț' => 't',
        'ù'..='ü' | 'ū' | 'ů' | 'ű' | 'ų' => 'u',
        'ý' | 'ÿ' => 'y',
        'ź' | 'ż' | 'ž' => 'z',
        c => c,
    };
    text.to_lowercase().chars().map(letter).collect()
}

/// `query` is folded and has no spaces around it.
fn fit(query: &str, label: &str, context: &str) -> Option<Fit> {
    let label = fold(label);
    if label == query {
        return Some(Fit::Whole);
    }
    if label.starts_with(query) {
        return Some(Fit::Start);
    }
    let apart = |c: char| !c.is_alphanumeric();
    let mut places = label.match_indices(query).peekable();
    if places.peek().is_some() {
        let word = places.any(|(at, _)| label[..at].ends_with(apart));
        return Some(if word { Fit::Word } else { Fit::Inside });
    }
    let context = fold(context);
    let words: Vec<_> = label.split(apart).chain(context.split(apart)).collect();
    let mut typed = query
        .split(apart)
        .filter(|part| !part.is_empty())
        .peekable();
    let any = typed.peek().is_some();
    if any && typed.all(|part| words.iter().any(|word| word.starts_with(part))) {
        return Some(Fit::Words);
    }
    let mut letters = label.chars();
    query
        .chars()
        .filter(|c| !c.is_whitespace())
        .all(|wanted| letters.by_ref().any(|letter| letter == wanted))
        .then_some(Fit::Letters)
}

/// A title, which is empty above search results, and its rows.
type Section<'a> = (&'static str, Vec<&'a Entry>);

/// The best matches first, and among equals the order of `entries`. Guesses
/// count only when nothing really has the query in it: "studio" is the group
/// Studio North and not "Startup and window".
fn found<'a>(query: &str, entries: &'a [Entry]) -> Vec<&'a Entry> {
    // People write a channel or a person like this.
    let query = fold(query.trim().trim_start_matches(['#', '@']));
    let mut rows: Vec<_> = entries
        .iter()
        .filter_map(|entry| Some((fit(&query, &entry.label, &entry.context)?, entry)))
        .collect();
    rows.sort_by_key(|(fit, _)| *fit);
    let sure = rows.first().is_some_and(|(fit, _)| *fit < Fit::Letters);
    rows.into_iter()
        .filter(|(fit, _)| !sure || *fit < Fit::Letters)
        .map(|(_, entry)| entry)
        .collect()
}

/// Everything to find, and where the user was before.
struct Everything {
    entries: Vec<Entry>,
    /// The latest first, without the place on screen.
    recent: Vec<RowId>,
    here: Option<RowId>,
}

impl Everything {
    /// What shows before anything is typed. A place stands there once.
    fn opening(&self) -> Vec<Section<'_>> {
        let find = |id: &RowId| self.entries.iter().find(|entry| entry.id == *id);
        let recent: Vec<_> = self.recent.iter().filter_map(find).take(RECENT).collect();
        let mut unread: Vec<_> = self
            .entries
            .iter()
            .filter(|entry| entry.kind != Kind::Action && entry.badge.any())
            .filter(|entry| Some(&entry.id) != self.here.as_ref())
            .filter(|entry| !recent.iter().any(|shown| shown.id == entry.id))
            .collect();
        // What calls you first.
        unread.sort_by_key(|entry| Reverse(matches!(entry.badge, Badge::Mention(_))));
        unread.truncate(UNREAD);
        let actions = self.entries.iter();
        let actions = actions.filter(|entry| entry.kind == Kind::Action).collect();
        vec![("Recent", recent), ("Unread", unread), ("Actions", actions)]
    }

    fn sections<'a>(&'a self, query: &str, pasted: Option<&'a Entry>) -> Vec<Section<'a>> {
        if query.trim().is_empty() {
            return self.opening();
        }
        // Nobody who pastes a link looks for a name with its letters.
        let rows = match pasted {
            Some(pasted) => vec![pasted],
            None => found(query, &self.entries),
        };
        vec![("", rows)]
    }
}

/// A link or a code that somebody sent, instead of a name.
fn pasted(query: &str, server: &str) -> Option<Entry> {
    let found = Pasted::read(query, server)?;
    let on = |address: &str| format!("On {address}");
    let (icon, label, context) = match &found {
        Pasted::Room { on: there, .. } => {
            let context = there.as_deref().map_or("Room link".into(), on);
            (Icon::Monitor, "Join this room".into(), context)
        }
        Pasted::Group(_) => (
            Icon::People,
            "Review this invitation".into(),
            "Group".into(),
        ),
        Pasted::Device(_) => (
            Icon::Device,
            "Link this device".into(),
            "Device code".into(),
        ),
        Pasted::Friend(code) => (
            Icon::PersonAdd,
            format!("Add {code}"),
            "Friend code".to_owned(),
        ),
        Pasted::Elsewhere(link) => {
            let (icon, label) = match link {
                AppLink::Group { .. } => (Icon::People, "Open this invitation"),
                AppLink::Device { .. } => (Icon::Device, "Open this link"),
            };
            let context = on(told_apart(origin(link), server));
            (icon, label.into(), context)
        }
        Pasted::Broken => return None,
    };
    let pick = Pick::Pasted(found);
    Some(Entry::new(RowId::Pasted, Lead::Icon(icon), label, pick).context(context))
}

fn everything(state: &AppState, groups: &Groups) -> Everything {
    let roster = groups.roster();
    let names = roster.names(&state.store);
    let mut entries = channels(groups);
    entries.extend(people(state, groups, names));
    entries.extend(groups.tiles().into_iter().map(|group| {
        let (id, pick) = (RowId::Group(group.id.clone()), Pick::Group(group.id));
        Entry::new(id, Lead::Icon(Icon::People), group.name, pick).context("Group")
    }));
    entries.extend(voice_channels(groups));
    entries.extend(state.hosted_rooms(names).map(|(name, room)| {
        let id = RowId::Room(room.room_id.clone());
        let pick = Pick::Room(room.viewer_url.clone());
        let label = match state.watches(room) {
            true => format!("{name}'s room"),
            false => format!("Join {name}'s room"),
        };
        Entry::new(id, Lead::Live(Icon::Monitor), label, pick).context(room_state(room))
    }));
    entries.extend(actions(state, groups));
    entries.extend(SettingsSection::all().map(|section| {
        let pick = Pick::Settings(section);
        Entry::action(section.icon(), section.label(), pick)
            .context("Settings")
            .hidden()
    }));

    let row = |place: &Place| match place {
        Place::Group {
            group,
            pane: Pane::Conversation(channel),
        } => Some(RowId::Channel(group.clone(), channel.clone())),
        Place::Direct { group } => {
            let direct = roster.group(group)?.direct.as_ref()?;
            Some(RowId::Person(direct.peer.clone()))
        }
        _ => None,
    };
    let here = groups.place().filter(|_| state.on_screen(Screen::Groups));
    let here = here.and_then(row);
    let mut recent: Vec<_> = groups.recent().iter().filter_map(row).collect();
    // Where you were lately also comes first among equal matches.
    let rank = |entry: &Entry| recent.iter().position(|id| *id == entry.id);
    entries.sort_by_key(|entry| rank(entry).unwrap_or(usize::MAX));
    recent.retain(|id| Some(id) != here.as_ref());
    Everything {
        entries,
        recent,
        here,
    }
}

fn channels(groups: &Groups) -> Vec<Entry> {
    let rows = groups.conversations().into_iter();
    rows.filter_map(|row| {
        let id = RowId::Channel(row.group.clone(), row.channel.clone());
        let pick = Pick::Channel(row.group, row.channel);
        let entry = Entry::new(id, Lead::Icon(Icon::Hash), row.name?, pick);
        Some(entry.context(row.context).badge(row.badge))
    })
    .collect()
}

/// One row for each person, whether a friend, a direct message or both.
fn people(state: &AppState, groups: &Groups, names: Names) -> Vec<Entry> {
    let directs = groups.directs();
    let row = |code: &str, pick| {
        let lead = Lead::Person(presence_of(state, groups, code));
        Entry::new(RowId::Person(code.to_owned()), lead, names.of(code), pick)
    };
    let mut rows: Vec<_> = directs
        .iter()
        .map(|direct| {
            let context = match direct.state {
                DirectState::Incoming => "Message request",
                DirectState::Outgoing => "Waiting for an answer",
                DirectState::Active => "Direct message",
                DirectState::Archived => "Ended",
            };
            let mut row = row(&direct.peer, Pick::Direct(direct.group.clone()));
            if direct.state != DirectState::Active {
                row.lead = Lead::Person(Presence::None);
            }
            row.context(context).badge(direct.badge)
        })
        .collect();
    let contacts = state.store.contacts.iter();
    let others = contacts.filter(|friend| !directs.iter().any(|row| row.peer == friend.code));
    rows.extend(others.map(|friend| {
        let mut row = row(&friend.code, Pick::Go(Screen::Friends));
        if friend.pending {
            row.lead = Lead::Person(Presence::None);
            return row.context(request_words(state, friend));
        }
        row.context("Friend")
    }));
    rows
}

/// The ones that can be joined, and the one you are in.
fn voice_channels(groups: &Groups) -> Vec<Entry> {
    let roster = groups.roster();
    let live = groups.live_calls();
    let mine = groups.call().map(|call| (call.group, call.channel));
    let mut rows = Vec::new();
    for group in roster.iter().filter(|group| group.direct.is_none()) {
        for channel in &group.channels {
            let place = (group.id.clone(), channel.id.clone());
            let here = mine.as_ref() == Some(&place);
            if !here && !groups.can_join_call(&group.id, &channel.id) {
                continue;
            }
            let call = live.iter();
            let call = call.filter(|call| (&call.group, &call.channel) == (&place.0, &place.1));
            let people = call.map(|call| call.people.len()).sum::<usize>() + usize::from(here);
            let (label, lead) = match (here, people) {
                (true, _) => (channel.name.clone(), Lead::Live(Icon::Speaker)),
                (false, 0) => (format!("Join {}", channel.name), Lead::Icon(Icon::Speaker)),
                _ => (format!("Join {}", channel.name), Lead::Live(Icon::Speaker)),
            };
            let context = match people {
                0 => group.name.clone(),
                people => format!("{}, {people} here", group.name),
            };
            let id = RowId::Channel(place.0.clone(), place.1.clone());
            let pick = Pick::Voice(place.0, place.1);
            rows.push(Entry::new(id, lead, label, pick).context(context));
        }
    }
    rows
}

fn actions(state: &AppState, groups: &Groups) -> Vec<Entry> {
    let mut rows = Vec::new();
    if let Some(call) = groups.call() {
        let act = |icon, label, act| Entry::action(icon, label, Pick::Call(act));
        let place = format!("{}, {}", call.channel_name, call.group_name);
        let open = Entry::action(Icon::Speaker, "Go to the call", Pick::OpenCall);
        rows.push(open.context(place));
        rows.extend(call.mic().map(|mic| match mic {
            CallAct::Mute => act(Icon::MicOff, "Mute", mic).keys("Shift M"),
            mic => act(Icon::Mic, "Unmute", mic).keys("Shift M"),
        }));
        rows.extend(call.deafen().map(|deafen| match deafen {
            CallAct::Deafen => act(Icon::HeadphonesOff, "Deafen", deafen).keys("Shift D"),
            deafen => act(Icon::Headphones, "Undeafen", deafen).keys("Shift D"),
        }));
        if call.may_share() {
            rows.push(act(Icon::ShareScreen, "Share screen", CallAct::ShareScreen));
        } else if call.share.on() {
            rows.push(act(Icon::StopShare, "Stop sharing", CallAct::StopShare));
        }
        rows.push(act(Icon::LeaveCall, "Leave call", CallAct::Leave));
    }
    let room = match &state.session {
        Session::None => None,
        Session::Hosting { .. } => Some("Go to your room"),
        Session::Watching { .. } => Some("Go to the room you're watching"),
    };
    let go = |icon, label, screen| Entry::action(icon, label, Pick::Go(screen));
    rows.extend(room.map(|label| go(Icon::Monitor, label, Screen::Room)));
    rows.extend([
        Entry::action(Icon::ShareScreen, "Create a room", Pick::Create).keys("N"),
        Entry::action(Icon::Link, "Join with a link or code", Pick::Join),
        Entry::action(Icon::PersonAdd, "Add a friend", Pick::AddFriend).keys("Shift A"),
        Entry::action(Icon::Plus, "Add a group", Pick::AddGroup),
        go(Icon::Settings, "Settings", Screen::Settings).keys(","),
        go(Icon::Home, "Home", Screen::Home).hidden(),
        Entry::action(Icon::Close, crate::closing::QUIT, Pick::Quit)
            .keys("Q")
            .hidden(),
    ]);
    let requests = state.friend_requests().count();
    let friends = Entry::action(Icon::People, "Friends", Pick::AddFriend).hidden();
    rows.push(match requests {
        0 => friends,
        1 => friends.context("Friend request"),
        _ => friends.context("Friend requests"),
    });
    if let Some(friends) = rows.last_mut() {
        friends.badge = Badge::Mention(u32::try_from(requests).unwrap_or(u32::MAX));
    }
    rows
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Move {
    First,
    Next,
    Previous,
    Stay,
}

/// The place of the marked row after a key press. The mark stays with what it
/// stands for when the list changes. If that is gone, the first row has it.
fn marked(rows: &[&RowId], selected: Option<&RowId>, movement: Move) -> usize {
    let same = |row: &&RowId| Some(*row) == selected;
    let current = rows.iter().position(same).unwrap_or(0);
    match movement {
        Move::First => 0,
        Move::Next => (current + 1).min(rows.len().saturating_sub(1)),
        Move::Previous => current.saturating_sub(1),
        Move::Stay => current,
    }
}

pub fn command_palette(
    ctx: &egui::Context,
    pal: &Palette,
    state: &mut AppState,
    groups: &mut Groups,
) {
    if !matches!(state.overlay, Overlay::Palette { .. }) {
        return;
    }
    let all = everything(state, groups);
    let server = &state.store.settings.signaling_server;
    let Overlay::Palette { query, selected } = &mut state.overlay else {
        return;
    };
    let sheet = Sheet::new("palette", "Search").width(560.0).finder();
    let out = sheet.show(ctx, pal, |ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        let hint = "Find a place or person, or paste a link or code";
        let hidden = is_secret(query, false);
        let (_, bar) = ui.allocate_space(vec2(ui.available_width() - 8.0, 52.0));
        let (field, cancel) = place::ends(
            ui,
            bar,
            |ui| finder_field(ui, pal, query, ("Search", hint), hidden),
            |ui| Button::ghost("Cancel").shortcut("Esc").show(ui, pal),
        );
        if cancel.clicked() {
            return Some(Pick::Cancel);
        }
        let enter = submitted(ui, &field);
        hairline(ui, pal);
        let pasted = pasted(query, server);
        let sections = all.sections(query, pasted.as_ref());
        let rows: Vec<&Entry> = sections.iter().flat_map(|(_, rows)| rows.clone()).collect();
        let focused = field.has_focus();
        let movement = ui.input(|input| match () {
            () if field.changed() => Move::First,
            () if !focused => Move::Stay,
            () if input.key_pressed(Key::ArrowDown) => Move::Next,
            () if input.key_pressed(Key::ArrowUp) => Move::Previous,
            () => Move::Stay,
        });
        let ids: Vec<_> = rows.iter().map(|entry| &entry.id).collect();
        let at = marked(&ids, selected.as_ref(), movement);
        *selected = rows.get(at).map(|entry| entry.id.clone());
        let list = ResultList {
            sections: &sections,
            at,
            movement,
        };
        let (clicked, over) = list.show(ui, pal, query, focused.then_some(field.id));
        // The mark follows the pointer, but only while it moves. A list that
        // changes under a resting one keeps its mark.
        let moves = |event: &Event| matches!(event, Event::PointerMoved(_));
        if let Some(over) = over.filter(|_| ui.input(|input| input.events.iter().any(moves))) {
            *selected = Some(over);
        }
        clicked.or_else(|| rows.get(at).filter(|_| enter).map(|row| row.pick.clone()))
    });
    match out.inner {
        Some(pick) => go(state, groups, pick),
        None if out.dismissed => state.close_overlay(),
        None => {}
    }
}

/// What was found, with the row that Enter opens.
struct ResultList<'a> {
    sections: &'a [Section<'a>],
    at: usize,
    movement: Move,
}

impl ResultList<'_> {
    /// Returns what was clicked, and the row under the pointer.
    fn show(
        self,
        ui: &mut Ui,
        pal: &Palette,
        query: &str,
        focused_field: Option<egui::Id>,
    ) -> (Option<Pick>, Option<RowId>) {
        let moved = self.movement != Move::Stay;
        let (mut clicked, mut over) = (None, None);
        finder_results(ui, pal, moved && self.at == 0, |ui| {
            let mut index = 0;
            for (title, rows) in self.sections {
                if rows.is_empty() {
                    continue;
                }
                if !title.is_empty() {
                    ui.add_space(if index > 0 { 8.0 } else { 0.0 });
                    section(ui, pal, title, |_| {});
                }
                for entry in rows {
                    // Tab can take the keyboard to Clear or Cancel. Only the control
                    // that would act on Enter gets the ring and active descendant.
                    let field = focused_field.filter(|_| index == self.at);
                    let row = result(ui, pal, entry, field.is_some());
                    if let Some(field) = field {
                        if moved && index > 0 {
                            row.scroll_to_me(None);
                        }
                        // A screen reader follows the mark, not the field.
                        let id = row.id.accesskit_id();
                        ui.ctx().accesskit_node_builder(field, |node| {
                            node.set_active_descendant(id);
                        });
                    }
                    if row.clicked() {
                        clicked = Some(entry.pick.clone());
                    }
                    if row.hovered() {
                        over = Some(entry.id.clone());
                    }
                    index += 1;
                }
            }
            if index == 0 {
                nothing(ui, pal, query);
            }
        });
        (clicked, over)
    }
}

fn result(ui: &mut Ui, pal: &Palette, entry: &Entry, marked: bool) -> egui::Response {
    let row = NavRow::new(&entry.label);
    let row = match entry.lead {
        Lead::Icon(icon) => row.icon(icon),
        Lead::Live(icon) => row.icon_colored(icon, pal.green),
        Lead::Person(presence) => row.avatar(&entry.label, presence),
    };
    let about = match entry.keys.is_empty() {
        true => &entry.context,
        false => &entry.keys,
    };
    let row = match about.is_empty() {
        true => row,
        false => row.caption(about),
    };
    row.badge(entry.badge)
        .unread(entry.badge.any())
        .id_salt(&entry.id)
        .result(marked)
        .show(ui, pal)
}

fn nothing(ui: &mut Ui, pal: &Palette, query: &str) {
    let (title, body) = match Pasted::read(query, "") {
        Some(_) => (
            "This link doesn't work here",
            "Some of it may be missing. Copy the whole link.",
        ),
        None => (
            "Nothing matches",
            "Look for a group, a channel, a person or a setting by its name.",
        ),
    };
    let margin = Margin::symmetric(8, 12);
    Frame::NONE.inner_margin(margin).show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 4.0;
        ui.set_width(ui.available_width());
        ui.add(plain(strong(title, 13.5, pal.text_bright)));
        wrapped(ui, text(body, 12.5, pal.text_muted));
    });
}

/// Every way out of the search closes it.
fn go(state: &mut AppState, groups: &mut Groups, pick: Pick) {
    state.close_overlay();
    match pick {
        Pick::Cancel => return,
        Pick::Go(screen) => return state.go(screen),
        Pick::Settings(section) => return state.open_settings(section),
        Pick::Create => return state.open_create(),
        Pick::Join => return state.open_join(),
        Pick::Room(url) => return state.join_room(url),
        Pick::Voice(group, channel) => return state.join_call(group, channel),
        Pick::Call(act) => return groups.call_act(act),
        Pick::Quit => return state.quit(),
        Pick::AddFriend => return state.open_friend_form(),
        Pick::Pasted(Pasted::Room { url, .. }) => return state.join_room(url),
        Pick::Pasted(found) => return found.follow(state, groups),
        Pick::AddGroup => groups.open_add(),
        Pick::Group(id) => groups.open_group(&id),
        Pick::Channel(group, channel) => groups.open_channel(&group, &channel),
        Pick::Direct(group) => groups.open_direct(&group),
        Pick::OpenCall => {
            groups.open_call();
        }
    }
    state.go(Screen::Groups);
}

#[cfg(test)]
mod tests {
    use super::Move::{First, Next, Previous, Stay};
    use super::*;

    fn labels(rows: Vec<&Entry>) -> Vec<&str> {
        rows.into_iter().map(|row| row.label.as_str()).collect()
    }

    fn entry(label: &'static str, context: &str) -> Entry {
        Entry::action(Icon::Hash, label, Pick::AddGroup).context(context)
    }

    #[test]
    fn the_highlight_stays_with_what_it_stands_for() {
        let [a, b, c] = ["a", "b", "c"].map(RowId::Action);
        let next = |rows: &[&RowId], selected: &RowId, movement: Move| {
            marked(rows, Some(selected), movement)
        };
        let rows = [&a, &b, &c];
        assert_eq!(next(&rows, &a, Previous), 0);
        assert_eq!(next(&rows, &b, Next), 2);
        assert_eq!(next(&rows, &c, Next), 2);
        assert_eq!(next(&rows, &c, Previous), 1);
        assert_eq!(next(&rows, &c, First), 0);
        assert_eq!(marked(&rows, None, Stay), 0);
        // Sorted anew, with one more, and with that one gone.
        assert_eq!(next(&[&c, &a, &b], &a, Stay), 1);
        assert_eq!(next(&[&c, &a, &b], &a, Next), 2);
        assert_eq!(next(&[&b, &c], &a, Stay), 0);
        assert_eq!(next(&[], &a, Next), 0);
    }

    #[test]
    fn a_label_fits_by_its_words_its_context_or_its_letters() {
        let room = |query: &str| fit(&fold(query), "Create a room", "Ctrl");
        assert_eq!(room("create a room"), Some(Fit::Whole));
        assert_eq!(room("CREATE"), Some(Fit::Start));
        assert_eq!(room("room"), Some(Fit::Word));
        assert_eq!(room("oom"), Some(Fit::Inside));
        assert_eq!(room("room create"), Some(Fit::Words));
        assert_eq!(room("crm"), Some(Fit::Letters));
        assert_eq!(room("settings"), None);
        assert_eq!(room("zzz"), None);
        assert_eq!(fit("mara", "Join Mara's room", ""), Some(Fit::Word));
        assert_eq!(fit("zzz", "Join Mara's room", ""), None);
        assert_eq!(fit("crew gen", "general", "Weekend crew"), Some(Fit::Words));
        assert_eq!(fit("trail", "hiking-trails", ""), Some(Fit::Word));
        assert_eq!(fit("rail", "hiking-trails", ""), Some(Fit::Inside));
        // Only dashes are no words that every label has.
        assert_eq!(fit("--", "general", "Weekend crew"), None);
    }

    #[test]
    fn names_are_found_without_their_accents() {
        for (typed, name) in [
            ("kovacs", "Mara Kovács"),
            ("KOVÁCS", "Mara Kovács"),
            ("soren", "Søren Østergård"),
            ("ostergard", "Søren Østergård"),
            ("lukasz", "Łukasz"),
        ] {
            assert!(fit(&fold(typed), name, "") < Some(Fit::Inside), "{typed}");
            assert!(fit(&fold(typed), name, "").is_some(), "{typed}");
        }
    }

    #[test]
    fn letters_in_order_count_only_when_nothing_has_the_query_in_it() {
        let entries = [
            entry("Startup and window", "Settings"),
            entry("Create a room", ""),
            entry("Studio North", "Group"),
            entry("design-review", "Studio North"),
        ];
        let shown = |query: &str| labels(found(query, &entries));
        assert_eq!(shown("studio"), ["Studio North", "design-review"]);
        assert_eq!(shown("stdo"), ["Startup and window", "Studio North"]);
        assert!(shown("zzz").is_empty());
    }

    #[test]
    fn the_best_match_comes_first_and_equals_keep_their_order() {
        let entries = [
            entry("announcements", "Studio North"),
            entry("general", "Weekend crew"),
            entry("general", "Studio North"),
            entry("generals-and-kings", "Board games"),
            entry("Join Mara's room", "Sharing, 4 here"),
            entry("Mara Kovács", "Direct message"),
        ];
        let shown = |query: &str| labels(found(query, &entries));
        assert_eq!(
            shown("general"),
            ["general", "general", "generals-and-kings"]
        );
        assert_eq!(shown("#gen"), ["general", "general", "generals-and-kings"]);
        assert_eq!(shown("@mara"), ["Mara Kovács", "Join Mara's room"]);
        let first = found("general", &entries)[0];
        assert_eq!(first.context, "Weekend crew");
        assert_eq!(found("studio gen", &entries)[0].context, "Studio North");
    }

    #[test]
    fn a_link_or_a_code_is_told_from_a_name() {
        const CODE: &str = "0123456789ab4def8123456789abcdef";
        let row = |text: &str| {
            let row = pasted(text, "https://clarity.example")?;
            Some((row.label, row.context))
        };
        for (text, label, context) in [
            (
                " https://clarity.example/r/ABCDEFGH?access=public#key ",
                "Join this room",
                "Room link",
            ),
            (
                "https://friends.example/r/ABCDEFGH#key",
                "Join this room",
                "On friends.example",
            ),
            (CODE, "Review this invitation", "Group"),
            (
                &format!("https://clarity.example/join#{CODE}"),
                "Review this invitation",
                "Group",
            ),
            (
                &format!("https://friends.example/join#{CODE}"),
                "Open this invitation",
                "On friends.example",
            ),
            ("K7QM4-RTX9P", "Link this device", "Device code"),
            (
                "https://friends.example/link#K7QM4-RTX9P",
                "Open this link",
                "On friends.example",
            ),
            (" clr-abcd-efgh ", "Add clr-ABCD-EFGH", "Friend code"),
        ] {
            assert_eq!(row(text), Some((label.into(), context.into())), "{text}");
        }
        // Without its key a link opens nothing.
        let broken = "https://clarity.example/r/ABCDEFGH";
        for name in ["", "trailmap", "general", "clr", broken, "Zoë"] {
            assert_eq!(row(name), None, "{name}");
        }
    }

    #[test]
    fn a_pasted_link_stands_alone() {
        let all = Everything {
            entries: vec![entry("https", ""), entry("Create a room", "")],
            recent: Vec::new(),
            here: None,
        };
        let server = "https://clarity.example";
        let link = pasted("https://clarity.example/r/ROOMAAAA#create", server);
        let [(_, rows)] = &all.sections("https", link.as_ref())[..] else {
            panic!("one section");
        };
        assert_eq!(labels(rows.clone()), ["Join this room"]);
        let [(_, rows)] = &all.sections("create", None)[..] else {
            panic!("one section");
        };
        assert_eq!(labels(rows.clone()), ["Create a room"]);
    }

    #[test]
    fn it_opens_with_where_you_were_and_then_what_is_new() {
        let place = |id: &str, badge| {
            let id = RowId::Group(id.to_owned());
            let RowId::Group(name) = &id else {
                unreachable!()
            };
            Entry::new(id.clone(), Lead::Icon(Icon::Hash), name, Pick::AddGroup).badge(badge)
        };
        let id = |id: &str| RowId::Group(id.to_owned());
        let all = Everything {
            entries: vec![
                place("read", Badge::None),
                place(
                    "muted",
                    Badge::Muted {
                        unread: 12,
                        mentions: 1,
                    },
                ),
                place("some", Badge::Unread(9)),
                place("open", Badge::Unread(2)),
                place("recent", Badge::Unread(1)),
                place("calls you", Badge::Mention(1)),
                entry("Create a room", ""),
                entry("About", "Settings").hidden(),
            ],
            recent: vec![id("recent"), id("gone")],
            here: Some(id("open")),
        };
        let shown: Vec<_> = all
            .sections(" ", None)
            .into_iter()
            .map(|(title, rows)| (title, labels(rows)))
            .collect();
        assert_eq!(
            shown,
            [
                ("Recent", vec!["recent"]),
                ("Unread", vec!["calls you", "some"]),
                ("Actions", vec!["Create a room"]),
            ]
        );
    }
}
