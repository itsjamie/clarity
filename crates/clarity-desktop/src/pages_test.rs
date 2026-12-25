//! Home, Friends, the first run, Add a group, message requests and the
//! dialogs, used the way a person does. The window is that of `app_test.rs`.
use super::*;
use crate::groups::explanation;
use clarity_protocol::code;
use egui::accesskit::Role;

impl Bench<Window> {
    /// Adds friends who added you back, by code alone, so that the server tells
    /// about them. Their names come from the groups.
    fn befriend(&mut self, codes: &[String]) {
        let state = self.state();
        for code in codes {
            state.add_friend_as(code, "").unwrap();
            state.store.contacts.confirm(code);
            let away = clarity_protocol::FriendPresence {
                code: code.clone(),
                online: false,
                hosting: None,
                name: None,
                last_seen_seconds_ago: None,
            };
            state.presence_view.friends.insert(code.clone(), away);
        }
        self.settle();
    }

    /// The row of a page with this title.
    #[track_caller]
    fn row(&self, title: &str) -> &Seen {
        let mut rows = self
            .seen()
            .filter(|seen| seen.role == Role::Label && Part::Page.holds(seen))
            // Some of its words stand elsewhere alone.
            .filter(|seen| seen.rect.width() > 300.0);
        rows.find(|seen| seen.name == title)
            .unwrap_or_else(|| panic!("no row {title:?} among {:?}", self.names()))
    }

    /// What it says below its title.
    fn line(&self, title: &str) -> &str {
        self.row(title).description.as_deref().unwrap_or_default()
    }

    /// The controls in it, from left to right.
    fn controls(&self, title: &str) -> Vec<&Seen> {
        let row = self.row(title).rect;
        let mut controls: Vec<_> = self
            .seen()
            .filter(|seen| seen.control && row.contains(seen.rect.center()))
            .collect();
        controls.sort_by(|a, b| a.rect.left().total_cmp(&b.rect.left()));
        controls
    }

    fn offered_in(&self, title: &str) -> Vec<&str> {
        let controls = self.controls(title);
        controls.iter().map(|seen| seen.name.as_str()).collect()
    }

    #[track_caller]
    fn click_in_row(&mut self, title: &str, control: &str) {
        self.go_and_click(|bench| {
            let controls = bench.controls(title);
            let found = controls.iter().find(|seen| seen.name == control);
            found
                .unwrap_or_else(|| panic!("no {control:?} in {title:?}"))
                .rect
        });
    }

    /// Opens the menu of a friend and picks something in it.
    #[track_caller]
    fn pick_for(&mut self, friend: &str, item: &str) {
        self.click_in_row(friend, &format!("More for {friend}"));
        self.click_at(self.get_as(Role::MenuItem, item).rect.center());
        self.settle();
    }

    /// Replaces what the field with the cursor holds.
    fn rewrite(&mut self, text: &str) {
        self.keys(Modifiers::COMMAND, Key::A);
        self.write(text);
        self.settle();
    }

    fn enter(&mut self) {
        self.key(Key::Enter);
        self.settle();
    }

    /// What a screen reader is told right away, because it went wrong.
    fn alerts(&self) -> Vec<&str> {
        let alerts = self.seen().filter(|seen| seen.role == Role::Alert);
        alerts.map(|seen| seen.name.as_str()).collect()
    }

    /// The one thing that went wrong is this, said once.
    #[track_caller]
    fn assert_wrong(&self, sentence: &str) {
        assert_eq!(self.alerts(), [sentence]);
        let words = self.texts();
        let times = words.iter().filter(|(text, ..)| text == sentence).count();
        assert_eq!(times, 1, "{sentence:?}");
    }

    /// The titles on the page, from the top.
    fn headings(&self) -> Vec<&str> {
        let mut headings: Vec<_> = self
            .seen()
            .filter(|seen| seen.role == Role::Heading && Part::Page.holds(seen))
            .collect();
        headings.sort_by(|a, b| a.rect.top().total_cmp(&b.rect.top()));
        headings.iter().map(|seen| seen.name.as_str()).collect()
    }

    fn last_sent(&mut self) -> Option<GroupCommand> {
        self.groups().sent().last().cloned()
    }
}

/// Somebody who is in none of your groups, so nobody says who they are.
fn stranger() -> String {
    code::encode(&[99; 32])
}

#[test]
fn friends_are_listed_by_what_they_do_each_with_what_fits() {
    let mut bench = window(NORMAL);
    let more = [Person::Tomas, Person::Ren, Person::Dan].map(Person::code);
    bench.befriend(&more);
    bench.befriend(&[stranger()]);
    bench.state().toggle_pin(&Person::Dan.code());
    bench.scene("friends");
    let stranger = stranger();
    let rows = [
        ("Mara Kovács", "In their room, 5 here", "Join <>'s room"),
        // Pinned, so before Priya, who is just as present.
        ("Dan Reyes", "In Lounge, Weekend crew", "Message <>"),
        ("Priya Nair", "In Lounge, Weekend crew", "Message <>"),
        ("Tomás Ito", "Offline, message request sent", ""),
        ("Ren Aoki", "Offline", "Answer request from <>"),
        (&stranger, "Offline", "Add a name for <>"),
    ];
    let mut above = 0.0;
    for (name, line, offer) in rows {
        let mut offers = vec![offer.replace("<>", name), format!("More for {name}")];
        offers.retain(|offer| !offer.is_empty());
        assert_eq!(bench.line(name), line);
        assert_eq!(bench.offered_in(name), offers, "{name}");
        let top = bench.row(name).rect.top();
        assert!(top > above, "{name} is further down");
        above = top;
    }
    bench.assert_no_id_clash();
}

#[test]
fn message_opens_the_conversation_or_asks_for_one_and_says_when_that_failed() {
    let mut bench = window(NORMAL);
    bench.befriend(&[Person::Dan, Person::Ren].map(Person::code));
    bench.scene("friends");
    bench.click_in_row("Dan Reyes", "Message Dan Reyes");
    let ask = GroupCommand::RequestDirect {
        group_id: "crew".into(),
        code: Person::Dan.code(),
    };
    assert_eq!(bench.last_sent(), Some(ask.clone()));
    assert!(bench.state().on_screen(Screen::Friends));
    let button = |bench: &Bench<Window>| bench.controls("Dan Reyes")[0].clone();
    assert!(button(&bench).busy);
    bench.groups().answer(Err(GroupError::RateLimited));
    bench.settle();
    bench.assert_wrong(explanation(GroupError::RateLimited));
    let row = bench.row("Dan Reyes").rect;
    let why = bench.text(explanation(GroupError::RateLimited));
    assert!(row.contains_rect(why), "beside the person it is about");
    assert!(!button(&bench).busy && button(&bench).enabled);
    bench.click_in_row("Dan Reyes", "Message Dan Reyes");
    assert!(bench.alerts().is_empty(), "this try has not failed");
    assert_eq!(bench.last_sent(), Some(ask));

    // Ren asked before.
    bench.click_in_row("Ren Aoki", "Answer request from Ren Aoki");
    assert!(bench.has("Ren Aoki wants to message you"));

    // The row of somebody in a room offers that first, and the menu the rest.
    let mut bench = window(NORMAL);
    bench.scene("friends");
    bench.pick_for("Mara Kovács", "Message");
    bench.assert_writing("Message Mara Kovács", NORMAL);
}

#[test]
fn the_menu_of_a_friend_pins_names_copies_and_removes() {
    let priya = Person::Priya.code();
    let mut bench = window(NORMAL);
    bench.scene("friends");
    bench.pick_for("Priya Nair", "Pin");
    assert!(bench.state().pinned(&priya) && bench.has("Pinned"));
    bench.pick_for("Priya Nair", "Unpin");
    assert!(!bench.state().pinned(&priya) && !bench.has("Pinned"));

    bench.pick_for("Priya Nair", "Copy friend code");
    assert_eq!(bench.copied(), Some(priya.as_str()));

    bench.pick_for("Priya Nair", "Rename");
    assert!(bench.has("Rename Priya Nair"));
    assert_eq!(bench.focused(), "Nickname");
    bench.rewrite("Pri");
    bench.enter();
    assert_eq!(bench.state().overlay, Overlay::None);
    assert_eq!(bench.line("Pri"), "In Lounge, Weekend crew");
    assert_eq!(bench.focused(), "More for Pri", "back where it came from");
    bench.pick_for("Pri", "Rename");
    // Your name for Priya is gone, so the one that Priya chose is back.
    bench.rewrite(" ");
    bench.enter();
    bench.row("Priya Nair");

    bench.pick_for("Priya Nair", "Remove friend");
    assert!(bench.has("Remove Priya Nair?"));
    bench.enter();
    assert!(
        bench.state().store.contacts.name_of(&priya).is_some(),
        "Enter alone removes nobody"
    );
    bench.pick_for("Priya Nair", "Remove friend");
    bench.click("Remove Priya Nair");
    bench.settle();
    assert_eq!(bench.state().store.contacts.name_of(&priya), None);
    assert!(!bench.has("More for Priya Nair"));
    assert_eq!(bench.state().overlay, Overlay::None);
}

#[test]
fn removing_a_friend_says_what_really_ends() {
    let mut bench = window(NORMAL);
    let stranger = stranger();
    bench.befriend(std::slice::from_ref(&stranger));
    bench.scene("friends");
    bench.pick_for("Priya Nair", "Remove friend");
    // Their group still shows who is online.
    let mut body = "You'll no longer see each other's rooms. The groups you share and your \
                    direct messages stay.";
    assert!(bench.has(body), "{:?}", bench.names());
    bench.click("Cancel");
    bench.settle();
    bench.pick_for(&stranger, "Remove friend");
    body = "You'll no longer see each other's rooms, or when the other one is online.";
    assert!(bench.has(body), "{:?}", bench.names());
}

#[test]
fn the_room_you_are_in_is_opened_and_not_joined_again() {
    let mut bench = window(NORMAL);
    bench.watch("idle");
    let friends = &mut bench.state().presence_view.friends;
    let mara = friends.get_mut(&Person::Mara.code());
    let room = mara.and_then(|mara| mara.hosting.as_mut());
    // Another secret, but the same room.
    room.expect("open in the demo").viewer_url = "https://clarity.example/r/demo-room#key".into();
    for (screen, row) in [
        (Screen::Home, "Mara Kovács's room"),
        (Screen::Friends, "Mara Kovács"),
    ] {
        bench.state().go(screen);
        bench.settle();
        assert_eq!(bench.offered_in(row)[0], "Open Mara Kovács's room");
        // The sidebar has a row for the room, so it offers nothing beside Mara.
        let join = |seen: &Seen| seen.name.starts_with("Join") && Part::Sidebar.holds(seen);
        assert!(!bench.seen().any(join));
        bench.click_in_row(row, "Open Mara Kovács's room");
        assert!(bench.state().on_screen(Screen::Room));
        assert!(bench.state().session.watching().is_some());
    }
    bench.state().leave_session();
    bench.state().go(Screen::Friends);
    bench.settle();
    let offered = bench.offered_in("Mara Kovács");
    assert_eq!(offered[0], "Join Mara Kovács's room");
}

#[test]
fn a_friend_is_added_by_code_with_a_name_and_the_cursor_waits_for_the_next() {
    const WRONG: &str = "That isn't a friend code. It looks like clr-ABCD-EFGH.";
    let mut bench = window(NORMAL);
    bench.scene("alone.home");
    bench.click_in(Part::Page, "Add a friend");
    assert!(bench.state().on_screen(Screen::Friends));
    assert_eq!(bench.focused(), "Friend code");
    bench.write("clr-1234");
    bench.enter();
    bench.assert_wrong(WRONG);
    let field = bench.get("Friend code").rect;
    assert!(bench.text(WRONG).top() > field.bottom());
    assert_eq!(bench.focused(), "Friend code", "to correct it");
    assert_eq!(bench.draft("Friend code"), "clr-1234");
    bench.write("5");
    bench.settle();
    assert!(bench.alerts().is_empty(), "nobody has tried this one");

    // However it was typed.
    let dan = Person::Dan.code();
    bench.rewrite(&dan.to_lowercase());
    bench.key(Key::Tab);
    assert_eq!(bench.focused(), "Nickname");
    bench.write("Danny");
    bench.enter();
    let line = bench.line("Danny").to_owned();
    assert!(line.starts_with("Waiting for an answer"), "{line}");
    assert!(line.ends_with(&dan), "the code to compare: {line}");
    assert_eq!(bench.draft("Friend code") + &bench.draft("Nickname"), "");
    assert_eq!(bench.focused(), "Friend code");
    bench.click_in_row("Danny", "Cancel the request to Danny");
    assert!(bench.state().store.contacts.is_empty());
    assert!(bench.has("No friends yet"));
}

#[test]
fn home_starts_with_who_waits_for_an_answer_and_takes_it_there() {
    const REN: &str = "Ren Aoki wants to message you";
    const JULES: &str = "Jules Martin wants to be friends";
    let mut bench = window(NORMAL);
    let order = ["Home", "Waiting for you", "Happening now", "Unread"];
    assert_eq!(bench.headings()[..4], order);
    let from = |person: Person, place| format!("{place}, {}", person.code());
    assert_eq!(bench.line(REN), from(Person::Ren, "From Weekend crew"));
    assert_eq!(bench.line(JULES), from(Person::Jules, "Friend code"));
    let ren = [
        "Decline messages from Ren Aoki",
        "Accept messages from Ren Aoki",
    ];
    assert_eq!(bench.offered_in(REN), ren);
    let jules = ["Ignore Jules Martin", "Accept Jules Martin"];
    assert_eq!(bench.offered_in(JULES), jules);

    bench.click_in_row(REN, ren[0]);
    let decline = GroupCommand::DismissDirect {
        id: "dm-ren".into(),
    };
    assert_eq!(bench.last_sent(), Some(decline));
    let row = bench.controls(REN);
    assert!(row[0].busy && !row[1].enabled, "one answer at a time");
    bench.groups().answer(Err(GroupError::Unavailable));
    bench.settle();
    bench.assert_wrong(explanation(GroupError::Unavailable));
    // Nobody reads that within a double click, which counts once.
    bench.wait(1.0);
    bench.click_in_row(REN, ren[0]);
    let mut roster = bench.groups().roster().to_vec();
    roster.retain(|group| group.id != "dm-ren");
    let groups = roster;
    bench.groups().answer(Ok(GroupReply::Snapshot { groups }));
    bench.settle();
    assert!(!bench.has(REN));
    assert!(bench.state().on_screen(Screen::Home));

    bench.click_in_row(JULES, jules[1]);
    let code = Person::Jules.code();
    assert!(bench.state().store.contacts.name_of(&code).is_some());
    assert!(!bench.has(JULES));
    assert!(bench.state().on_screen(Screen::Home));
    assert!(!bench.headings().contains(&"Waiting for you"));
}

#[test]
fn somebody_from_no_group_of_yours_says_who_they_are_and_keeps_that_name() {
    const ASKS: &str = "Noor Haddad wants to be friends";
    let noor = stranger();
    for screen in [Screen::Home, Screen::Friends] {
        let mut bench = window(NORMAL);
        let state = bench.state();
        state.go(screen);
        state.presence_view.requests = vec![noor.clone()];
        state.presence_view.request_names = vec![clarity_protocol::SharedName {
            code: noor.clone(),
            name: "Noor Haddad".into(),
        }];
        bench.settle();
        // Anybody can choose any name, so the code is there to compare.
        assert_eq!(bench.line(ASKS), format!("Friend code, {noor}"));
        bench.click_in_row(ASKS, "Accept Noor Haddad");
        assert!(!bench.has(ASKS), "{screen:?}");
        bench.state().store.contacts.confirm(&noor);
        bench.state().go(Screen::Friends);
        bench.settle();
        // The server has said nothing about them yet.
        assert_eq!(bench.line("Noor Haddad"), noor);
    }
}

const LOST: PresenceLinkState =
    PresenceLinkState::Running(clarity_client::presence::PresenceState::Reconnecting);

#[test]
fn without_the_server_nobody_is_here_and_try_now_asks_again() {
    // The picture in their last row of the sidebar.
    let looks = |bench: &Bench<Window>, person: Person| {
        let rows = bench.seen().filter(|seen| Part::Sidebar.holds(seen));
        let row = rows.filter(|seen| seen.name == person.name()).last();
        let row = row.expect("a row of theirs").rect;
        let mut boxes = bench.boxes().into_iter();
        let picture = boxes.find(|b| row.contains_rect(b.rect) && b.rect.width() < 40.0);
        picture.expect("their picture").fill
    };
    let mut bench = window(NORMAL);
    bench.scene("friends");
    let mara = Person::Mara.name();
    assert_eq!(bench.line(mara), "In their room, 5 here");
    assert!(!says_who_is_here(&bench).is_empty());
    let online = looks(&bench, Person::Mara);
    bench.scene("offline");
    assert_ne!(
        looks(&bench, Person::Jules),
        online,
        "an ended conversation"
    );
    for person in [Person::Mara, Person::Priya] {
        assert_eq!(looks(&bench, person), online, "not as if they were away");
    }
    for person in [Person::Mara, Person::Priya] {
        let name = person.name();
        assert_eq!(bench.line(name), person.code(), "to tell people apart");
        let offers = [format!("Message {name}"), format!("More for {name}")];
        assert_eq!(bench.offered_in(name), offers);
    }
    let join = |bench: &Bench<Window>| bench.names().iter().any(|n| n.starts_with("Join"));
    assert_eq!(says_who_is_here(&bench), [] as [&str; 0]);
    assert!(!join(&bench));
    // Somebody asked, and the answer can wait here for the server.
    assert!(bench.has("Jules Martin wants to be friends"));
    bench.click("Try now");
    assert!(std::mem::take(&mut bench.state().presence_view.hurry));

    bench.state().go(Screen::Home);
    bench.settle();
    assert!(!bench.headings().contains(&"Happening now"));
    assert_eq!(says_who_is_here(&bench), [] as [&str; 0]);
    let said = |name| bench.names().iter().filter(|n| **n == name).count();
    assert_eq!(said(crate::state::UNREACHABLE), 1, "once for both");
}

#[test]
fn the_form_says_what_became_of_a_friend_request_until_it_is_answered() {
    let dan = Person::Dan;
    let waits = format!(
        "Your request to {} goes out once you're connected.",
        dan.name()
    );
    let sent = format!(
        "Request sent to {}. It waits 10 minutes for an answer.",
        dan.name()
    );
    let known = PresenceLinkState::Running(clarity_client::presence::PresenceState::Connected);
    let ask = |bench: &mut Bench<Window>| {
        bench.focus("Friend code");
        bench.write(&dan.code());
        bench.enter();
    };
    let mut bench = window(NORMAL);
    bench.scene("friends");
    bench.state().presence_view.show(LOST);
    bench.settle();
    ask(&mut bench);
    assert!(bench.spoken().contains(&waits.as_str()));
    bench.state().presence_view.show(known);
    bench.settle();
    assert!(bench.spoken().contains(&sent.as_str()));
    bench.state().store.contacts.confirm(&dan.code());
    bench.settle();
    assert!(!bench.has(&sent), "now they are a friend");

    bench.state().remove_friend(&dan.code());
    bench.settle();
    ask(&mut bench);
    assert!(bench.spoken().contains(&sent.as_str()));
    bench.write("clr-");
    bench.settle();
    assert!(!bench.has(&sent), "the form is about somebody else");
}

/// It goes out with the next connection, and nobody can answer it before.
#[test]
fn a_friend_request_says_everywhere_that_it_still_has_to_go_out() {
    let dan = Person::Dan.name();
    let mut bench = window(NORMAL);
    bench.scene("friends");
    bench.state().presence_view.show(LOST);
    bench.settle();
    bench.focus("Friend code");
    bench.write(&Person::Dan.code());
    bench.enter();
    let known = PresenceLinkState::Running(clarity_client::presence::PresenceState::Connected);
    for (link, words) in [(LOST, "Not sent yet"), (known, "Waiting for an answer")] {
        bench.state().presence_view.show(link);
        bench.settle();
        let line = bench.line(dan).to_owned();
        assert!(line.starts_with(&format!("{words}, expires in 10 minutes")));
        assert!(bench.has(words), "at the clock in the sidebar");
        bench.keys(Modifiers::COMMAND, Key::K);
        bench.write("dan");
        bench.settle();
        let found = bench
            .seen()
            .any(|seen| seen.name == dan && seen.description.as_deref() == Some(words));
        assert!(found, "in the search");
        bench.key(Key::Escape);
        bench.settle();
    }
}

#[test]
fn the_page_of_a_room_that_ended_says_that_the_server_is_away() {
    let mut bench = window(NORMAL);
    bench.watch("ended");
    assert!(!bench.has(crate::state::UNREACHABLE));
    bench.state().presence_view.show(LOST);
    bench.settle();
    assert!(bench.has(crate::state::UNREACHABLE));
    bench.click("Try now");
    assert!(bench.state().presence_view.hurry);
    // A room that goes on has a connection of its own.
    bench.watch("live");
    assert!(!bench.has(crate::state::UNREACHABLE));
}

/// It went on saying "Mara is in Lounge with you" after Mara had left, because the server tells the
/// two about calls one after the other.
#[test]
fn home_asks_the_call_you_are_in_who_else_is_there() {
    const ALL: &str = "Mara Kovács, Dan Reyes and Priya Nair are in Lounge with you";
    const DAN: &str = "Dan Reyes is in Lounge with you";
    let mut bench = window(NORMAL);
    let ctx = bench.ctx.clone();
    // It doesn't know yet, but the group does.
    bench.scene("call-joining.home");
    assert!(bench.has(ALL), "{:?}", bench.names());
    bench.scene("call-away.home");
    assert!(bench.has(ALL));
    bench.groups().call_pauses(&ctx, false);
    bench.settle();
    assert!(bench.has(DAN) && !bench.has(ALL));
    // The call goes on without the server that knows the groups.
    bench.groups().lose_connection(Instant::now());
    bench.settle();
    assert!(bench.has(DAN));
    assert_eq!(bench.offered_in(DAN), ["Open Lounge"]);
    bench
        .groups()
        .call_says(&ctx, vec![VoiceEvent::Roster(vec![])]);
    bench.settle();
    assert!(!bench.names().iter().any(|n| n.contains("in Lounge")));
}

/// Their voice is still in the call, and the list of the call still names them. Home is about company.
#[test]
fn home_names_nobody_you_blocked_in_the_call_you_are_in() {
    let mut bench = window(NORMAL);
    bench.scene("call-away.home");
    assert!(bench.has("Mara Kovács, Dan Reyes and Priya Nair are in Lounge with you"));
    let block = |bench: &mut Bench<Window>, names: &[&str]| {
        let mut groups = bench.groups().roster().to_vec();
        for member in &mut groups[0].members {
            member.blocked = member.name.as_deref().is_some_and(|n| names.contains(&n));
        }
        bench.groups().push_roster(groups);
        bench.settle();
    };
    block(&mut bench, &["Dan Reyes"]);
    assert!(bench.has("Mara Kovács and Priya Nair are in Lounge with you"));
    block(&mut bench, &["Dan Reyes", "Mara Kovács", "Priya Nair"]);
    let named: Vec<_> = bench
        .names()
        .into_iter()
        .filter(|n| n.contains("Lounge with you"))
        .collect();
    assert!(named.is_empty(), "{named:?}");
}

#[test]
fn accepting_messages_on_home_leads_to_the_conversation() {
    let mut bench = window(NORMAL);
    let groups = bench.accepted("dm-ren");
    bench.click_in_row(
        "Ren Aoki wants to message you",
        "Accept messages from Ren Aoki",
    );
    let accept = GroupCommand::AcceptDirect {
        id: "dm-ren".into(),
    };
    assert_eq!(bench.last_sent(), Some(accept));
    bench.groups().answer(Ok(GroupReply::Snapshot { groups }));
    bench.settle();
    bench.assert_writing("Message Ren Aoki", NORMAL);
}

const NOTHING_ELSE: &str =
    "Nothing else is going on. Open rooms, other calls and new messages show up here.";

#[test]
fn home_says_that_nothing_is_going_on_only_when_it_knows() {
    const QUIET: &str = "It's quiet right now. Open rooms, calls and new messages show up here.";
    const NEW: &str = "Your friends' rooms, calls and messages will appear here.";
    let mut bench = window(NORMAL);
    // Alone in a call. Nobody would call that quiet.
    bench.scene("quiet.groups.read.call-alone.home");
    assert!(bench.has(NOTHING_ELSE) && !bench.has(QUIET));
    let mut bench = window(NORMAL);
    bench.scene("quiet.groups.read.home");
    assert!(bench.has(QUIET));
    assert_eq!(bench.headings(), ["Home", "Start something"]);
    // Without the friends, or without the groups, it knows only a part.
    bench.state().presence_view.show(LOST);
    bench.settle();
    assert!(!bench.has(QUIET));
    let mut bench = window(NORMAL);
    bench.scene("quiet.groups.read.home");
    bench.groups().lose_connection(Instant::now());
    bench.settle();
    assert!(!bench.has(QUIET));
    let mut bench = window(NORMAL);
    bench.scene("quiet.groups.connecting.home");
    assert!(!bench.has(QUIET) && !bench.has(NEW));

    let mut bench = window(NORMAL);
    bench.scene("alone.groups.empty.home");
    assert!(bench.has(NEW));
    for (row, action) in [
        ("Share your screen", "Create a room"),
        ("Got an invitation?", "Join with a link or code"),
        ("Bring your friends", "Add a friend"),
        ("Talk as a group", "Add a group"),
    ] {
        assert_eq!(bench.offered_in(row), [action]);
    }
}

#[test]
fn a_name_from_before_others_saw_it_is_announced_on_home_once() {
    let news = "Friends and people in your groups now see your name, Sam.";
    for (answer, screen, next) in [
        ("OK", Screen::Home, "Create a room"),
        ("Change name", Screen::Settings, "Display name"),
    ] {
        let mut bench = window(NORMAL);
        bench.scene("quiet.groups.read.name-shows.friends");
        assert!(!bench.has(news));
        bench.scene("home");
        assert!(bench.has(news));
        bench.focus(answer);
        bench.enter();
        assert!(bench.state().on_screen(screen));
        assert_eq!(bench.focused(), next);
        bench.scene("home");
        assert!(!bench.has(news));
        let saved = clarity_identity::Store::open_in(bench.state().store.dir());
        assert!(saved.expect("the same profile").settings.told_name_shows);
    }
}

#[test]
fn whoever_loses_the_window_to_a_fault_reads_why_it_opened_again() {
    let news = "Clarity Share had a problem and opened again by itself. If you were in a call or \
                a room, join it again.";
    let mut bench = window(NORMAL);
    bench.scene("quiet.groups.read.home");
    assert!(!bench.has(news));
    bench.scene("came-back.home");
    assert!(bench.has(news));
    bench.focus("OK");
    bench.enter();
    assert!(!bench.has(news));
    assert_eq!(bench.focused(), "Create a room");
}

#[test]
fn a_name_that_nobody_sees_or_that_says_so_itself_is_no_news() {
    let news = "Friends and people in your groups now see your name";
    let told = |bench: &mut Bench<Window>, name: &str| {
        let identity = bench.state().store.identity.as_mut();
        identity.expect("made for the test").set_display_name(name);
        bench.scene("home");
        let said = bench
            .names()
            .into_iter()
            .find(|name| name.starts_with(news));
        said.map(str::to_owned)
    };
    let mut bench = window(NORMAL);
    assert_eq!(told(&mut bench, "Sam"), None, "the first run said so");
    bench.scene("name-shows");
    assert_eq!(told(&mut bench, ""), None);
    // Nobody gets this one.
    assert_eq!(told(&mut bench, &Person::Mara.code()), None);
    // Others see it like this.
    let long = format!(" Sam \u{202e} {}", "S".repeat(60));
    let shown = format!("{news}, Sam {}.", "S".repeat(36));
    assert_eq!(told(&mut bench, &long), Some(shown));
    // The field for it says who sees it, so whoever chooses one there knows.
    bench.scene("profile");
    bench.focus("Display name");
    bench.rewrite("Alex");
    bench.enter();
    bench.scene("home");
    assert!(!bench.names().iter().any(|name| name.starts_with(news)));
}

#[test]
fn home_leads_to_the_open_room_and_offers_no_second_one() {
    let mut bench = window(NORMAL);
    let ctx = bench.ctx.clone();
    bench.state.app.seed_demo_presenter(&ctx, "idle");
    bench.scene("quiet.groups.read.home");
    assert!(!bench.has("Share your screen") && !bench.has("Create a room"));
    assert!(bench.has(NOTHING_ELSE));
    assert_eq!(bench.offered_in("Your room is open"), ["Go to your room"]);
    bench.click("Go to your room");
    assert!(bench.state.app.state.on_screen(Screen::Room));
    assert!(matches!(bench.state.app.state.overlay, Overlay::None));
}

#[test]
fn a_room_of_yours_that_is_open_without_you_comes_first_and_leads_back() {
    const ROW: &str = "Your room is still open";
    let ways = ["Close room", "Go back to your room"];
    let mut bench = window(NORMAL);
    bench.scene("groups.call-away.home.left");
    let first = bench.row(ROW).rect.top();
    assert!(first > bench.get("Happening now").rect.top());
    assert!(first < bench.row("Mara Kovács's room").rect.top());
    let line = bench.line(ROW);
    let time = line.strip_prefix("It closes in ").expect(line);
    assert!(time.ends_with(" seconds without you."), "{line}");
    assert_eq!(bench.offered_in(ROW), ways);

    // It is like opening a room: you can't be in the call as well.
    bench.click_in_row(ROW, ways[1]);
    assert!(bench.has("Leave the call in Lounge?"));
    let back = SessionStart::Back(crate::room::demo::left_room());
    let asked = matches!(&bench.state().overlay, Overlay::Leave { then, .. } if *then == back);
    assert!(asked, "{:?}", bench.state().overlay);
    bench.click("Stay in call");
    bench.settle();
    assert_eq!(bench.offered_in(ROW), ways, "nothing has changed");

    // Its server hears of it, which here is this test.
    let door = std::net::TcpListener::bind("127.0.0.1:0").expect("a port");
    let server = format!("http://{}", door.local_addr().expect("an address"));
    let here = crate::left_room::LeftRoom {
        server,
        ..crate::room::demo::left_room()
    };
    bench.state().left_rooms.add(here, Instant::now());
    bench.settle();
    bench.click_in_row(ROW, ways[0]);
    assert!(!bench.has(ROW), "at once");
    bench.online(|app, ctx, frame| app.drive_session(ctx, frame));
    let (tell, called) = std::sync::mpsc::channel();
    std::thread::spawn(move || tell.send(door.accept().is_ok()));
    let called = called.recv_timeout(std::time::Duration::from_secs(20));
    assert_eq!(called, Ok(true));
}

#[test]
fn a_room_that_you_go_back_to_leaves_home_and_stays_as_silent_as_it_was() {
    use crate::host::RoomSound;
    let mut bench = window(NORMAL);
    for silenced in [true, false] {
        let room = crate::left_room::LeftRoom {
            // Nobody answers there.
            server: "http://127.0.0.1:9".into(),
            silenced,
            ..crate::room::demo::left_room()
        };
        bench.state().left_rooms.add(room.clone(), Instant::now());
        bench.online(|app, ctx, frame| app.start(ctx, frame, SessionStart::Back(room)));
        let state = bench.state();
        assert!(state.on_screen(Screen::Room));
        assert_eq!(state.left_rooms.open(Instant::now()).count(), 0);
        let sound = &state.session.hosting().expect("the room").sound;
        assert_eq!(*sound == RoomSound::Off, silenced);
    }
}

#[test]
fn the_time_that_a_left_room_has_counts_down_by_itself() {
    use std::{sync::mpsc::channel, time::Duration};
    let mut bench = window(NORMAL);
    let (ask, asked) = channel();
    let ask = std::sync::Mutex::new(ask);
    bench.ctx.set_request_repaint_callback(move |info| {
        let _ = ask.lock().expect("no panic").send(info.delay);
    });
    let second = Duration::from_secs(1);
    let soon = |bench: &mut Bench<Window>| {
        bench.settle();
        let _ = asked.try_iter().count();
        bench.step(vec![]);
        asked.try_iter().any(|delay| delay <= second)
    };
    bench.scene("quiet.groups.read.home");
    assert!(!soon(&mut bench), "nothing changes by itself");
    bench.scene("left");
    assert!(soon(&mut bench));
}

#[test]
fn home_puts_mentions_and_direct_messages_first_and_can_open_the_rest() {
    let mut bench = window(NORMAL);
    bench.scene("groups.flood.home");
    let conversations = bench.groups().conversations();
    let new = |row: &&groups::Conversation| row.badge.any();
    let all = conversations.iter().filter(new).count();
    let mention = |row: &groups::Conversation| matches!(row.badge, ui::Badge::Mention(_));
    let yours = |row: &&groups::Conversation| row.name.is_none() || mention(row);
    let yours: Vec<_> = conversations.iter().filter(new).filter(yours).collect();
    assert!(all > 8 && !yours.is_empty() && yours.len() < 8, "{all}");
    let top = bench.get("Unread").rect.bottom();
    let end = bench.get("Start something").rect.top();
    let mut rows: Vec<_> = bench
        .seen()
        .filter(|seen| seen.control && Part::Page.holds(seen))
        .filter(|seen| (top..end).contains(&seen.rect.top()))
        .collect();
    rows.sort_by(|a, b| a.rect.top().total_cmp(&b.rect.top()));
    let more = format!("Show {} more conversations", all - 8);
    let fewer = "Show fewer conversations";
    assert_eq!(rows.len(), 9);
    assert_eq!(rows[8].name, more);
    // Mentions and direct messages lead. Those have no name of their own here.
    for (yours, row) in yours.iter().zip(&rows) {
        let name = yours.name.as_deref();
        assert!(name.is_none_or(|name| row.name == name), "{}", row.name);
    }
    bench.focus(&more);
    bench.key(Key::Enter);
    bench.settle();
    assert_eq!(bench.focused(), fewer);
    let top = bench.get(fewer).rect.bottom();
    let end = bench.get("Start something").rect.top();
    let rest: Vec<_> = bench
        .seen()
        .filter(|seen| seen.control && Part::Page.holds(seen))
        .filter(|seen| (top..end).contains(&seen.rect.top()))
        .map(|seen| seen.name.clone())
        .collect();
    assert_eq!(rest.len(), all - 8);
    bench.invoke(fewer);
    bench.settle();
    assert!(bench.has(&more));
    bench.invoke(&more);
    bench.settle();
    bench.key(Key::Tab);
    bench.settle();
    assert!(rest.iter().any(|name| name == bench.focused()));
    bench.key(Key::Enter);
    bench.settle();
    assert_eq!(bench.state().home_unread, crate::home::UnreadList::Summary);
}

#[test]
fn a_new_room_lets_somebody_in_even_without_friends() {
    const NOBODY: &str = "You have no friends here yet, so nobody could join. Choose another \
                          option, or add a friend first.";
    let access = |bench: &Bench<Window>| bench.draft("Who can join");
    let kept = |bench: &mut Bench<Window>| bench.state().store.settings.room_access;
    let mut bench = window(SMALL);
    bench.scene("alone.home");
    bench.keys(Modifiers::COMMAND, Key::N);
    bench.settle();
    assert_eq!(access(&bench), "Ask me first");
    // No room opens in this window, so the dialog stays.
    bench.click("Create room");
    bench.settle();
    let usual = RoomAccess::FriendsOnly;
    assert_eq!(kept(&mut bench), usual, "nobody chose the other one");

    bench.click("Who can join");
    bench.settle();
    bench.click("Friends only");
    bench.settle();
    assert_eq!(access(&bench), "Friends only");
    bench.assert_wrong(NOBODY);
    let dialog = bench.get_as(Role::Dialog, "Create a room").rect;
    assert!(dialog.contains_rect(bench.text(NOBODY)), "it wraps");
    assert!(!bench.get("Create room").enabled);
    bench.click("Who can join");
    bench.settle();
    bench.click("Anyone with the link");
    bench.settle();
    assert!(bench.alerts().is_empty());
    bench.click("Create room");
    bench.settle();
    assert_eq!(kept(&mut bench), RoomAccess::AnyoneWithLink);
}

/// It started with "Text" and wrote that over what somebody had set.
#[test]
fn a_new_room_starts_with_the_picture_that_the_settings_ask_for() {
    use clarity_identity::CaptureProfile::{Motion, Text};
    let mut bench = window(NORMAL);
    bench.scene("home");
    bench.state().store.settings.capture_profile = Motion;
    let kept = |bench: &mut Bench<Window>| bench.state().store.settings.capture_profile;
    bench.keys(Modifiers::COMMAND, Key::N);
    bench.settle();
    bench.text("Games and videos stay smooth, at 60 frames per second.");
    bench.click("Create room");
    bench.settle();
    assert_eq!(kept(&mut bench), Motion);
    bench.click("Text");
    bench.settle();
    bench.text("Small text stays sharp, at 30 frames per second.");
    assert_eq!(kept(&mut bench), Motion, "not before there is a room");
    bench.click("Create room");
    bench.settle();
    assert_eq!(kept(&mut bench), Text);
}

#[cfg(windows)]
#[test]
fn another_sound_forgets_what_the_last_check_found() {
    const FOUND: &str = "Nothing is playing. Start something and test again.";
    let mut bench = window(NORMAL);
    bench.scene("home.create-unheard");
    bench.text(FOUND);
    assert!(bench.spoken().contains(&FOUND), "somebody asked");
    assert!(bench.get("Test the sound").enabled);
    bench.click("Sound");
    bench.settle();
    bench.click("No sound");
    bench.settle();
    assert_eq!(bench.draft("Sound"), "No sound");
    bench.text("Viewers only see your screen.");
    assert!(!bench.has(FOUND) && !bench.get("Test the sound").enabled);
    bench.click("Sound");
    bench.settle();
    bench.click("Everything, with calls");
    bench.settle();
    let usual = "Viewers hear it while you share.";
    bench.text(usual);
    assert!(!bench.spoken().contains(&usual), "nobody asked");
    assert!(bench.get("Test the sound").enabled);
}

/// The dialog said "Viewers only see your screen.", as if somebody had chosen that.
#[cfg(windows)]
#[test]
fn a_new_room_says_why_this_windows_shares_no_sound() {
    use crate::presenter::AudioScope;
    let mut bench = window(NORMAL);
    bench.scene("home.create");
    bench.state().room_audio = AudioScope::Unsupported;
    bench.settle();
    bench.text("This version of Windows can't share the sound of single apps.");
    assert!(!bench.get("Test the sound").enabled);
    bench.click("Sound");
    bench.settle();
    bench.click("Everything, with calls");
    bench.settle();
    bench.text("Viewers hear it while you share.");
}

#[test]
fn every_dialog_keeps_its_words_inside() {
    for (scene, title) in [
        ("home.create", "Create a room"),
        ("alone.home.create-for-nobody", "Create a room"),
        ("home.create-unheard", "Create a room"),
        ("home.join-refused", "Join with a link or code"),
        ("home.join-group", "Join with a link or code"),
        ("home.elsewhere", "This invitation is for friends.example"),
        ("home.busy", "You're hosting a room"),
        ("call-away.home.leave-call", "Leave the call in Lounge?"),
        ("friends.rename-friend", "Rename Priya Nair"),
        ("friends.remove-friend", "Remove Priya Nair?"),
        (
            "settings.replace-identity",
            "Replace your identity on this device?",
        ),
    ] {
        for size in [NORMAL, SMALL] {
            let mut bench = window(size);
            bench.scene(scene);
            let dialog = bench.get_as(Role::Dialog, title).rect;
            let window = Rect::from_min_size(egui::Pos2::ZERO, size);
            assert!(window.contains_rect(dialog), "{scene} at {size:?}");
            // It is painted last, so all from its title on belongs to it.
            let words = bench.texts();
            let first = words.iter().rposition(|(text, ..)| text == title);
            let own = &words[first.expect("a title")..];
            assert!(own.len() > 2, "{scene}");
            for (text, rect, clip) in own {
                let inside = dialog.contains_rect(*rect) && clip.contains_rect(*rect);
                assert!(inside, "{text:?} in {scene} at {size:?}");
            }
            let first = bench.seen().find(|seen| seen.focused);
            let first = first.expect("Enter and typing have somewhere to go");
            assert!(dialog.contains_rect(first.rect), "{scene}");
        }
    }
}

/// The field on the page that adds a group.
const INVITATION: &str = "Invitation link or code";

#[test]
fn an_invitation_shows_while_it_is_typed_and_so_does_what_is_wrong_with_it() {
    let why = "That isn't a whole invitation. Copy all of it, and paste it here.";
    for (scene, create) in [("groups.add", true), ("groups.add-closed", false)] {
        let mut bench = window(NORMAL);
        bench.scene(scene);
        assert_eq!(bench.has("Group name"), create);
        assert_eq!(bench.focused(), INVITATION);
        bench.write("not-a-code");
        bench.settle();
        assert_eq!(bench.draft(INVITATION), "not-a-code");
        let field = bench.get(INVITATION).rect;
        assert!(field.contains_rect(bench.text("not-a-code")));
        bench.enter();
        assert_eq!(bench.last_sent(), None, "there is nothing to ask");
        bench.assert_wrong(why);
        let below = bench.text(why);
        assert!(below.top() > field.bottom() && below.left() < field.right());
        assert!(!bench.has("Dismiss") && !bench.has("Try again"));
        assert_eq!(bench.focused(), INVITATION);
        assert_eq!(bench.draft(INVITATION), "not-a-code");
        bench.write("2");
        bench.settle();
        assert!(bench.alerts().is_empty(), "this one has not been tried");
    }
}

#[test]
fn an_invitation_that_leads_nowhere_says_why_and_what_to_do() {
    const BACK: &str = "Back";
    const LEAVE: &str = "Not now";
    for (state, title, leave, next) in [
        (
            "offline",
            "Can't reach the server",
            LEAVE,
            Some("Try again"),
        ),
        ("gone", "This invitation no longer works", BACK, None),
        ("refused", "You can't join Film club", BACK, None),
        (
            "known",
            "You're already in Weekend crew",
            LEAVE,
            Some("Open group"),
        ),
    ] {
        for size in [NORMAL, SMALL] {
            println!("{state} at {size:?}");
            let mut bench = window(size);
            bench.scene(&format!("groups.invitation-{state}"));
            assert!(bench.has(title));
            assert!(!bench.has("Join group"));
            for name in [leave].into_iter().chain(next) {
                let button = bench.first_in(Part::Page, name).rect;
                let window = Rect::from_min_size(egui::Pos2::ZERO, size);
                assert!(window.contains_rect(button), "{name} is out of reach");
            }
            let open = if leave == BACK { LEAVE } else { BACK };
            assert!(!bench.has(open));
            bench.click_in(Part::Page, leave);
            assert_eq!(bench.groups().place(), Some(&Place::Add));
        }
    }
    let mut bench = window(NORMAL);
    bench.scene("groups.invitation-known");
    bench.click_in(Part::Page, "Open group");
    bench.assert_writing("Message #general", NORMAL);
    // Asking again may find what the server says now.
    let mut bench = window(NORMAL);
    bench.scene("groups.invitation-offline");
    bench.tab_to(Modifiers::NONE, "Try again");
    bench.enter();
    assert!(!bench.has("Can't reach the server"));
    bench.join_with_the_keyboard();
}

#[test]
fn joining_cannot_be_left_half_way_and_says_what_went_wrong() {
    let mut bench = window(NORMAL);
    bench.scene("groups.invitation");
    bench.tab_to(Modifiers::NONE, "Join group");
    bench.enter();
    assert!(bench.first_in(Part::Page, "Join group").busy);
    let leave = bench.first_in(Part::Page, "Not now");
    assert!(!leave.enabled, "it would not stop the joining");
    bench.enter();
    assert_eq!(bench.groups().sent().len(), 1, "once is enough");
    bench.groups().answer(Err(GroupError::Unavailable));
    bench.settle();
    bench.assert_wrong("The connection was lost before you were in. Try again.");
    assert!(bench.first_in(Part::Page, "Not now").enabled);
    assert!(!bench.first_in(Part::Page, "Join group").busy);
    // The keyboard is where it was, and goes where the answer is.
    assert_eq!(bench.focused(), "Join group");
    // The app looked whether it got in anyway, and it did not.
    let groups = bench.groups().roster().to_vec();
    bench.groups().answer(Ok(GroupReply::Snapshot { groups }));
    bench.settle();
    bench.enter();
    bench.groups().answer(Err(GroupError::InvalidInvite));
    bench.settle();
    assert_eq!(bench.focused(), "This invitation no longer works");
    bench.key(Key::Tab);
    assert_eq!(bench.focused(), "Back");
}

#[test]
fn a_group_that_could_not_be_created_says_so_below_its_name() {
    let mut bench = window(NORMAL);
    bench.scene("groups.add");
    bench.click("Group name");
    bench.write("Film club");
    bench.enter();
    let create = GroupCommand::Create {
        name: "Film club".into(),
    };
    assert_eq!(bench.last_sent(), Some(create));
    bench.groups().answer(Err(GroupError::LimitReached));
    bench.settle();
    let why = explanation(GroupError::LimitReached);
    bench.assert_wrong(why);
    let field = bench.get("Group name").rect;
    let below = bench.text(why);
    assert!(below.top() > field.bottom() && below.left() > field.left());
    assert_eq!(bench.focused(), "Group name");
    let button = |name| bench.first_in(Part::Page, name).rect;
    assert_eq!(button("Continue").y_range(), button("Create").y_range());
}

#[test]
fn typing_an_invitation_goes_on_when_the_list_of_groups_arrives() {
    let mut bench = window(NORMAL);
    let groups = bench.groups().roster().to_vec();
    bench.scene("groups.connecting.add");
    assert!(!bench.has("Group name"), "nobody knows yet");
    bench.write("half-");
    let before = bench.get(INVITATION).rect;
    bench.groups().answer(Ok(GroupReply::Snapshot { groups }));
    bench.settle();
    assert!(bench.has("Group name"));
    assert_ne!(bench.get(INVITATION).rect, before);
    bench.write("a-code");
    bench.settle();
    assert_eq!(bench.draft(INVITATION), "half-a-code");
}

#[test]
fn whoever_may_not_create_a_group_reads_how_they_get_into_one() {
    let how = "Whoever runs this server creates groups, and a link from a friend gets you into \
               one.";
    for (scene, closed) in [
        ("groups.not-enabled", false),
        ("groups.empty.add-closed", true),
        ("groups.add-closed", true),
        ("groups.empty.add", false),
        ("groups.add", false),
    ] {
        let mut bench = window(NORMAL);
        bench.scene(scene);
        assert_eq!(bench.has("Want a new group?"), closed, "{scene}");
        let words = bench.texts();
        let told = words.iter().any(|(text, ..)| text == how);
        assert_eq!(told, closed, "{scene}");
        bench.assert_plain_words();
    }
}

#[test]
fn a_message_request_says_who_asks_and_from_where_and_takes_one_answer() {
    let mut bench = window(NORMAL);
    bench.scene("groups.request");
    for words in [
        "Ren Aoki wants to message you",
        "You are both in Weekend crew.",
    ] {
        bench.text(words);
    }
    assert!(bench.has("Copy friend code"), "to check who this is");
    let dismiss = || GroupCommand::DismissDirect {
        id: "dm-ren".into(),
    };
    bench.click("Decline");
    bench.settle();
    assert_eq!(bench.last_sent(), Some(dismiss()));
    assert!(bench.get("Decline").busy && !bench.get("Accept").enabled);
    bench.groups().answer(Err(GroupError::Unavailable));
    bench.settle();
    bench.assert_wrong(explanation(GroupError::Unavailable));
    bench.click("Accept");
    bench.settle();
    assert!(bench.alerts().is_empty());
    assert!(bench.get("Accept").busy && !bench.get("Decline").enabled);
    bench.groups().answer(Err(GroupError::Unavailable));
    bench.settle();
    bench.click("More");
    bench.settle();
    bench.click("Block Ren Aoki");
    bench.settle();
    let block = GroupCommand::Block {
        code: Person::Ren.code(),
    };
    assert!(!bench.groups().sent().contains(&block), "asks first");
    bench.get_as(Role::Dialog, "Block Ren Aoki?");
    bench.click("Block");
    bench.settle();
    assert_eq!(bench.last_sent(), Some(block));

    let mut bench = window(NORMAL);
    bench.scene("groups.sent-request");
    bench.text("Waiting for Tomás Ito to accept");
    bench.click("Cancel request");
    bench.settle();
    let dismiss = GroupCommand::DismissDirect {
        id: "dm-tomas".into(),
    };
    assert_eq!(bench.last_sent(), Some(dismiss));
}

#[test]
fn the_first_run_points_at_what_is_missing_until_it_changes() {
    let mut bench = window(SMALL);
    bench.scene("onboarding");
    let identity = bench.state().store.identity.take();
    bench.settle();
    assert_eq!(bench.focused(), "Your name");
    bench.enter();
    bench.assert_wrong("Enter a name to continue.");
    assert_eq!(bench.focused(), "Your name");
    bench.write("Robin");
    bench.settle();
    assert!(bench.alerts().is_empty());
    // The link is still missing, which is no mistake yet.
    bench.enter();
    assert!(bench.alerts().is_empty());
    assert_eq!(bench.focused(), FIRST_LINK);
    bench.enter();
    let why = "Paste the link that a friend sent you, or enter the address of your server.";
    bench.assert_wrong(why);
    let before = bench.state().store.settings.signaling_server.clone();
    for (typed, why) in [
        (
            "my server",
            "That isn't a whole link or the address of a server.",
        ),
        ("k7qm4-rtx9p", "This is only a code."),
    ] {
        bench.rewrite(typed);
        bench.enter();
        let said = bench.alerts().join(" ");
        assert!(said.starts_with(why), "{typed}: {said}");
        assert_eq!(bench.focused(), FIRST_LINK);
        assert!(bench.state().store.identity.is_none());
        assert_eq!(bench.state().store.settings.signaling_server, before);
    }
    bench.rewrite("rooms.example/friends");
    assert!(bench.alerts().is_empty());
    bench.enter();
    let server = &bench.state().store.settings.signaling_server;
    assert_eq!(server, "https://rooms.example");
    assert!(bench.has("Welcome, Robin"));
    // The profile of this test is another one now.
    drop(identity);
}

/// The second field of the first run.
const FIRST_LINK: &str = "Invitation link or server address";

#[test]
fn whoever_has_only_a_link_lands_in_front_of_the_group() {
    for size in [NORMAL, SMALL] {
        let mut bench = window(size);
        bench.scene("onboarding");
        bench.state().store.identity = None;
        bench.settle();
        bench.assert_plain_words();
        // The link first, as people do who were just sent one.
        bench.click(FIRST_LINK);
        bench.write(&format!("https://friends.example/join#{CODE}"));
        bench.settle();
        let about = "This invitation is for friends.example. You see the group before you join it.";
        bench.text(about);
        let shown = |bench: &Bench<Window>| {
            let words = bench.texts();
            words.iter().any(|(text, ..)| text.contains(&CODE[..6]))
        };
        assert!(!shown(&bench), "what lets somebody in is hidden");
        bench.enter();
        bench.assert_wrong("Enter a name to continue.");
        assert_eq!(bench.focused(), "Your name");
        bench.write("Robin");
        bench.enter();
        assert!(bench.state().on_screen(Screen::Groups));
        let server = &bench.state().store.settings.signaling_server;
        assert_eq!(server, "https://friends.example");
        assert_eq!(bench.groups().place(), Some(&Place::Invitation));
        let window = Rect::from_min_size(egui::Pos2::ZERO, size);
        assert!(window.contains_rect(bench.first_in(Part::Sidebar, "Home").rect));
        assert!(!shown(&bench));
        // Nothing of it is on the disk.
        let settings = bench.state().store.dir().join("settings.json");
        let saved = std::fs::read_to_string(settings).expect("settings were saved");
        assert!(saved.contains("https://friends.example") && !saved.contains(CODE));
        assert_eq!(bench.state().link_draft, "");
    }
}

#[test]
fn the_smallest_window_shows_the_first_run_action_without_scrolling() {
    let size = vec2(940.0, 480.0);
    let window_rect = Rect::from_min_size(egui::Pos2::ZERO, size);
    for scene in ["onboarding", "onboarding-known"] {
        let mut bench = window(size);
        bench.scene(scene);
        for control in ["Your name", FIRST_LINK, "Continue"] {
            let rect = bench.get(control).rect;
            assert!(
                window_rect.contains_rect(rect),
                "{scene} {control}: {rect:?}"
            );
        }
        bench.enter();
        bench.assert_wrong("Enter a name to continue.");
        assert!(window_rect.contains_rect(bench.get("Continue").rect));
    }
}

#[test]
fn the_first_run_goes_on_without_a_link_where_the_server_is_known() {
    let mut bench = window(SMALL);
    bench.scene("onboarding-known");
    bench.write("Robin");
    bench.text("Optional. Leave blank to connect to clarity.example.");
    bench.click(FIRST_LINK);
    bench.write("https://rooms.example");
    assert_eq!(bench.draft(FIRST_LINK), "https://rooms.example");
    assert_eq!(bench.draft("Your name"), "Robin");
    bench.enter();
    let server = &bench.state().store.settings.signaling_server;
    assert_eq!(server, "https://rooms.example", "another one counts");
    assert!(bench.has("Welcome, Robin"));
    assert!(bench.state().store.settings.told_name_shows);
    let identity = bench.state().store.identity.as_ref();
    let code = identity.expect("made just now").friend_code();
    bench.click("Copy friend code");
    assert_eq!(bench.copied(), Some(code.as_str()));
    bench.click("Go to Home");
    bench.settle();
    assert!(bench.state().on_screen(Screen::Home));
}

/// Pages and dialogs of this area in every state they have.
const STATES: [&str; 81] = [
    "home",
    "quiet.groups.read.home",
    "name-shows.home",
    "came-back.home",
    "alone.groups.empty.home",
    "many-friends.groups.flood.home",
    "groups.connecting.home",
    "groups.offline.home",
    "groups.refused.home",
    "groups.lost-access.home",
    "groups.call-away.home",
    "groups.home.left",
    "friends",
    "many-friends.groups.flood.friends",
    "alone.groups.empty.friends",
    "wrong-code",
    "request-sent",
    "friends.rename-friend",
    "friends.remove-friend",
    "home.create",
    "alone.home.create",
    "alone.home.create-for-nobody",
    "home.create-unheard",
    "home.join",
    "home.join-refused",
    "home.join-group",
    "home.elsewhere",
    "home.busy",
    "groups.call-away.home.leave-call",
    "settings.replace-identity",
    "onboarding",
    "onboarding-known",
    "onboarding-link",
    "onboarding-refused",
    "onboarding-unsaved",
    "onboarding-code",
    "groups.add",
    "groups.add-wrong",
    "groups.invitation",
    "groups.invitation-looking",
    "groups.invitation-offline",
    "groups.invitation-gone",
    "groups.invitation-known",
    "groups.invitation-refused",
    "groups.invitation-full",
    "groups.invitation-joining",
    "groups.invitation-lost",
    "groups.add-closed",
    "groups.empty.add",
    "groups.empty.add-closed",
    "groups.not-enabled",
    "groups.offline.add",
    "groups.connecting.add",
    "groups.request",
    "groups.request-running",
    "groups.request-failed",
    "groups.sent-request",
    "groups.flood.request",
    "groups.device-code",
    "groups.device-code-running",
    "groups.device-code-lost",
    "groups.device-code-over",
    "groups.device-code-own",
    "groups.device-code-linked",
    "groups.device-code-recovered",
    "linked-devices",
    "linked-devices.devices-none",
    "linked-devices.devices-new",
    "linked-devices.devices-full",
    "linked-devices.devices-old-server",
    "linked-devices.devices-remove",
    "linked-devices.devices-linked",
    "linked-devices.devices-recovered",
    "linked-devices.devices-leave",
    "linked-devices.devices-removed",
    "linked-devices.devices-wrong-code",
    "linked-devices.devices-sheet",
    "linked-devices.devices-sheet-asking",
    "linked-devices.devices-sheet-failed",
    "linked-devices.devices-sheet-over",
    "linked-devices.devices-sheet-used",
];

#[test]
fn every_state_draws_at_every_size_without_cutting_words_at_the_side() {
    for scene in STATES {
        for (size, scale) in [(SMALL, 1.5), (NORMAL, 1.0), (vec2(2560.0, 1440.0), 1.0)] {
            let mut bench = window(size);
            bench.scale = scale;
            bench.scene(scene);
            bench.assert_no_id_clash();
            bench.assert_all_named();
            for (text, rect, clip) in bench.texts() {
                let shows = clip.y_range().intersects(rect.y_range());
                // Long names in the lists at the side end in "…".
                let fits = clip.x_range().expand(1.0).contains(rect.right());
                assert!(!shows || fits, "{text:?} in {scene} at {size:?}");
            }
        }
    }
}

#[test]
fn no_state_keeps_drawing_while_nothing_happens() {
    for scene in STATES {
        // A spinner turns for as long as the server takes.
        if ["running", "joining", "asking"]
            .iter()
            .any(|end| scene.ends_with(end))
        {
            continue;
        }
        let mut bench = window(NORMAL);
        bench.scene(scene);
        for _ in 0..10 {
            bench.step(vec![]);
        }
        assert!(!bench.moving, "{scene} asks for frame after frame");
    }
}
