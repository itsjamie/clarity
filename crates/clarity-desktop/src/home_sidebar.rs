//! The Home sidebar: Home, Friends, the room you are in, your direct
//! messages and your friends.

use egui::Ui;

use clarity_identity::Contact;
use clarity_protocol::DirectState;

use crate::chrome::{room_state, session_entry, sidebar_note, sidebar_rows};
use crate::friends::{Act, friend_menu, request_words};
use crate::groups::{Connection, DirectRow, Groups, Place};
use crate::icons::Icon;
use crate::names::Names;
use crate::state::{AppState, Screen};
use crate::theme::Palette;
use crate::ui::{
    Badge, Button, IconButton, NavRow, Presence, Size, context_menu, menu_item, section, skeleton,
    status_icon,
};

/// What a click asks for. It acts after the lists are drawn, because the
/// names in them are borrowed.
enum Click {
    Go(Screen),
    /// Open the form for a friend code.
    FriendForm,
    AddFriend(String),
    About(Act),
}

pub fn home_sidebar(ui: &mut Ui, pal: &Palette, state: &mut AppState, groups: &mut Groups) {
    let roster = groups.roster();
    let mut click = None;
    sidebar_rows(ui, "home sidebar", |ui| {
        let names = roster.names(&state.store);
        let requests = u32::try_from(state.friend_requests().count()).unwrap_or(u32::MAX);
        for (screen, label, icon, badge) in [
            (Screen::Home, "Home", Icon::Home, Badge::None),
            (
                Screen::Friends,
                "Friends",
                Icon::People,
                Badge::Mention(requests),
            ),
        ] {
            let row = NavRow::new(label)
                .icon(icon)
                .badge(badge)
                .unread(badge.any())
                .selected(state.on_screen(screen));
            if row.show(ui, pal).clicked() {
                click = Some(Click::Go(screen));
            }
        }
        if let Some(entry) = session_entry(state) {
            ui.add_space(8.0);
            let row = entry.row(pal).in_column();
            let row = row.selected(state.on_screen(Screen::Room));
            if row.show(ui, pal).clicked() {
                click = Some(Click::Go(Screen::Room));
            }
        }
        ui.add_space(12.0);
        // A server without groups has no direct messages either.
        if groups.loaded() || groups.connection() != Connection::NotEnabled {
            section(ui, pal, "Direct messages", |_| {});
            click = directs(ui, pal, state, groups, names).or(click.take());
            ui.add_space(12.0);
        }
        section(ui, pal, "Friends", |ui| {
            let add = IconButton::new(Icon::Plus, "Add a friend").size(28.0);
            if add.show(ui, pal).clicked() {
                click = Some(Click::FriendForm);
            }
        });
        click = friends(ui, pal, state, groups, names).or(click.take());
    });
    match click {
        Some(Click::Go(screen)) => state.go(screen),
        Some(Click::FriendForm) => state.open_friend_form(),
        Some(Click::AddFriend(code)) => state.add_friend(&code),
        Some(Click::About(act)) => act.take(state, groups),
        None => {}
    }
}

fn directs(
    ui: &mut Ui,
    pal: &Palette,
    state: &AppState,
    groups: &Groups,
    names: Names,
) -> Option<Click> {
    let rows = groups.directs();
    if rows.is_empty() {
        // Nothing is known before the first list. Home says when it failed.
        match groups.connection() {
            Connection::Connecting => skeleton(ui, pal, 3),
            _ if groups.loaded() => {
                sidebar_note(ui, pal, "Choose a friend or group member to message.")
            }
            _ => sidebar_note(ui, pal, "Not available right now."),
        }
        return None;
    }
    let mut click = None;
    for row in &rows {
        click = direct(ui, pal, state, groups, names, row).or(click);
    }
    click
}

/// A direct message. A request that waits for you has a second line that says
/// so, and the same red mark that Home counts.
fn direct(
    ui: &mut Ui,
    pal: &Palette,
    state: &AppState,
    groups: &Groups,
    names: Names,
    direct: &DirectRow,
) -> Option<Click> {
    let name = names.of(&direct.peer);
    let here = state.on_screen(Screen::Groups)
        && matches!(groups.place(), Some(Place::Direct { group }) if *group == direct.group);
    let presence = match direct.state {
        DirectState::Active => presence_of(state, groups, &direct.peer),
        _ => Presence::None,
    };
    let row = NavRow::new(name)
        .avatar(name, presence)
        .in_column()
        .id_salt(&direct.group)
        .selected(here)
        .dimmed(direct.state == DirectState::Archived)
        .unread(direct.badge.any())
        .badge(direct.badge)
        .status(|ui| match direct.state {
            DirectState::Incoming => {}
            DirectState::Outgoing => {
                status_icon(ui, pal, Icon::Clock, "Waiting for an answer", pal.text_dim);
            }
            DirectState::Archived => {
                status_icon(ui, pal, Icon::Archive, "Ended", pal.text_dim);
            }
            DirectState::Active if direct.draft && !here => {
                status_icon(ui, pal, Icon::Pencil, "Draft", pal.text_dim);
            }
            DirectState::Active => {}
        });
    let row = match direct.state {
        DirectState::Incoming => row.subtitle("Message request"),
        _ => row,
    };
    let row = row.show(ui, pal);
    let open = || Click::About(Act::Open(direct.group.clone()));
    let mut click = row.clicked().then(open);
    context_menu(ui, pal, &row, |ui| {
        if menu_item(ui, pal, Some(Icon::Copy), "Copy friend code").clicked() {
            ui.ctx().copy_text(direct.peer.clone());
        }
        if !names.is_contact(&direct.peer)
            && menu_item(ui, pal, Some(Icon::PersonAdd), "Add friend").clicked()
        {
            click = Some(Click::AddFriend(direct.peer.clone()));
        }
    });
    click
}

/// What is known about whether somebody is here. The server tells it about
/// friends. A group shows only who agreed to be seen, so not to see somebody
/// there says nothing.
pub fn presence_of(state: &AppState, groups: &Groups, code: &str) -> Presence {
    let friend = state.presence_view.friends.get(code);
    if friend.is_some_and(|friend| friend.online) || groups.roster().online(code) {
        Presence::Online
    } else if friend.is_some() {
        Presence::Offline
    } else {
        Presence::None
    }
}

/// Where a friend stands in the list: in a room, online, offline, and last
/// those who have not answered your request. Pinned friends lead each part.
pub fn rank(state: &AppState, groups: &Groups, contact: &Contact) -> (u8, bool) {
    let friend = state.presence_view.friends.get(&contact.code);
    let part = match friend.and_then(|friend| friend.hosting.as_ref()) {
        _ if contact.pending => 3,
        Some(_) => 0,
        None if presence_of(state, groups, &contact.code) == Presence::Online => 1,
        None => 2,
    };
    (part, !state.pinned(&contact.code))
}

fn friends(
    ui: &mut Ui,
    pal: &Palette,
    state: &AppState,
    groups: &Groups,
    names: Names,
) -> Option<Click> {
    let mut contacts: Vec<_> = state.store.contacts.iter().collect();
    if contacts.is_empty() {
        sidebar_note(ui, pal, "Nobody yet. Add someone with their friend code.");
        return None;
    }
    contacts.sort_by_key(|contact| rank(state, groups, contact));
    let directs = groups.directs();
    let mut click = None;
    for contact in contacts {
        // Their conversation, whether it is open, ended or a request.
        let direct = directs.iter().find(|row| row.peer == contact.code);
        click = friend(ui, pal, state, groups, names, contact, direct).or(click);
    }
    click
}

fn friend(
    ui: &mut Ui,
    pal: &Palette,
    state: &AppState,
    groups: &Groups,
    names: Names,
    contact: &Contact,
    direct: Option<&DirectRow>,
) -> Option<Click> {
    let code = &contact.code;
    let name = names.of(code);
    let friend = state.presence_view.friends.get(code);
    let room = friend.and_then(|friend| friend.hosting.as_ref());
    let presence = match contact.pending {
        true => Presence::None,
        false => presence_of(state, groups, code),
    };
    let seen = friend
        .filter(|_| presence == Presence::Offline)
        .and_then(|friend| friend.last_seen_seconds_ago)
        .map(clarity_core::ago_compact);
    let mut join = false;
    let row = NavRow::new(name)
        .avatar(name, presence)
        .in_column()
        .id_salt(code)
        .dimmed(contact.pending || presence == Presence::Offline)
        .status(|ui| {
            if state.pinned(code) {
                status_icon(ui, pal, Icon::StarFilled, "Pinned", pal.text_dim);
            }
            if contact.pending {
                let words = request_words(state, contact);
                status_icon(ui, pal, Icon::Clock, words, pal.text_dim);
            }
        });
    let row = match &seen {
        Some(seen) => row.caption(seen),
        None => row,
    };
    let about = room.map(room_state);
    let row = match &about {
        // The row of your room is right above.
        Some(about) if room.is_some_and(|room| state.watches(room)) => row.subtitle(about),
        Some(about) => row
            .subtitle(about)
            .trailing(|ui| {
                let theirs = format!("{name}'s room");
                let button = Button::neutral("Join").about(&theirs);
                join = button.size(Size::Compact).show(ui, pal).clicked();
            })
            .filled_end()
            .keep_trailing(),
        None => row,
    };
    let row = row.show(ui, pal);
    let mut click = row.clicked().then(|| match direct {
        Some(direct) => Click::About(Act::Open(direct.group.clone())),
        None => Click::Go(Screen::Friends),
    });
    if let Some(room) = room.filter(|_| join) {
        click = Some(Click::About(Act::Join(room.viewer_url.clone())));
    }
    context_menu(ui, pal, &row, |ui| {
        let messaging = groups.messaging(code);
        let act = friend_menu(ui, pal, state, names, contact, &messaging, false);
        click = act.map(Click::About).or(click.take());
    });
    click
}
