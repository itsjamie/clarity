//! The settings of a group and of the app, used with keys and clicks.
use super::*;
use crate::groups::Section;
use crate::groups::demo::{device_key, devices};
use crate::share_check::{Gap, ShareCheck};
use crate::state::SettingsSection;
use clarity_client::presence::{Redeemed, group_creator_key};
use clarity_client::{SharingGap, VideoCodecCapability, VideoCodecId};
use clarity_protocol::{GroupInvite, GroupRole, NotificationMode};
use egui::accesskit::Role;

/// One section of the settings of the group that this user owns.
fn group_settings(section: &str) -> Bench<Window> {
    let mut bench = window(NORMAL);
    bench.scene(&format!("groups.settings-{section}"));
    bench
}

impl Bench<Window> {
    /// The server did what was asked, and this changed in the first group.
    fn done(&mut self, change: impl FnOnce(&mut GroupSnapshot)) {
        let mut groups = self.groups().roster().to_vec();
        change(&mut groups[0]);
        self.groups().answer(Ok(GroupReply::Snapshot { groups }));
        self.settle();
    }

    #[track_caller]
    fn focus_and_enter(&mut self, name: &str) {
        self.focus(name);
        // The list of per-channel settings may scroll the control into view.
        self.wait(0.4);
        self.settle();
        assert_eq!(self.focused(), name);
        self.key(Key::Enter);
        self.settle();
    }

    /// Answers the question that is open with one of its buttons.
    #[track_caller]
    fn answer_question(&mut self, title: &str, button: &str) {
        let sheet = self.get_as(Role::Dialog, title).rect;
        let named = |seen: &&Seen| seen.control && seen.name == button;
        let inside = |seen: &&Seen| sheet.contains_rect(seen.rect);
        let button = self.seen().filter(named).find(inside);
        let button = button.expect("a button of the question").rect;
        self.click_at(button.center());
        self.settle();
    }

    /// Types this instead of what is in the field.
    #[track_caller]
    fn replace(&mut self, field: &str, text: &str) {
        self.focus(field);
        self.keys(Modifiers::COMMAND, Key::A);
        self.write(text);
        self.settle();
    }

    /// What is said below a field.
    #[track_caller]
    fn below(&self, field: &str) -> &str {
        self.get(field).description.as_deref().unwrap_or_default()
    }

    /// The display name that is saved.
    fn own_name(&mut self) -> &str {
        let identity = self.state().store.identity.as_ref();
        identity.expect("this user has one").display_name()
    }

    fn answer_with_a_device_code(&mut self) {
        self.groups().answer(Ok(GroupReply::DeviceLinkIssued {
            id: "code".into(),
            code: DEVICE_CODE.into(),
            seconds: 600,
        }));
        self.settle();
    }

    /// The names of controls that start like this, from top to bottom.
    fn rows(&self, start: &str) -> Vec<String> {
        let named = |seen: &&Seen| seen.control && seen.name.starts_with(start);
        let mut rows: Vec<_> = self.seen().filter(named).collect();
        rows.sort_by(|a, b| a.rect.top().total_cmp(&b.rect.top()));
        rows.iter().map(|seen| seen.name.clone()).collect()
    }

    /// The section that is open, or nothing outside of the settings.
    fn section(&mut self) -> Option<Section> {
        match self.groups().place() {
            Some(Place::Group {
                pane: Pane::Settings { section, .. },
                ..
            }) => Some(*section),
            _ => None,
        }
    }
}

fn channel(id: &str, kind: ChannelKind, group: &GroupSnapshot) -> clarity_protocol::GroupChannel {
    let mut like = group.channels.iter().filter(|c| c.kind == kind);
    let mut channel = like.next().expect("one of each kind").clone();
    (channel.id, channel.name) = (id.into(), id.into());
    channel
}

#[test]
fn enter_adds_a_channel_and_the_cursor_waits_for_the_next_one() {
    for (field, kind) in [
        ("Add a text channel", ChannelKind::Text),
        ("Add a voice channel", ChannelKind::Voice),
    ] {
        let mut bench = group_settings("channels");
        bench.click(field);
        for name in ["plans", "recipes"] {
            bench.write(name);
            bench.key(Key::Enter);
            bench.settle();
            let command = GroupCommand::CreateChannel {
                group_id: "crew".into(),
                name: name.into(),
                kind,
            };
            assert_eq!(bench.groups().sent(), [command]);
            // It shows until the server has it, and typing goes on there.
            assert_eq!(bench.draft(field), name);
            assert_eq!(bench.focused(), field);
            bench.done(|group| group.channels.push(channel(name, kind, group)));
            assert!(bench.has(&format!("Rename {name}")));
            assert_eq!(bench.draft(field), "");
            assert_eq!(bench.focused(), field);
        }
        // The other kind has a field of its own.
        bench.write("next");
        assert_eq!(bench.draft(field), "next");
        bench.assert_no_id_clash();
    }
}

#[test]
fn renaming_starts_with_the_name_selected_and_ends_where_it_started() {
    let mut bench = group_settings("channels");
    bench.focus_and_enter("Rename photos");
    assert_eq!(bench.focused(), "Name");
    assert_eq!(bench.draft("Name"), "photos");
    bench.write("pictures");
    assert_eq!(bench.draft("Name"), "pictures", "typing replaces it");
    bench.key(Key::Enter);
    bench.settle();
    let command = GroupCommand::RenameChannel {
        group_id: "crew".into(),
        channel_id: "photos".into(),
        name: "pictures".into(),
    };
    assert_eq!(bench.groups().sent(), [command]);
    assert_eq!(bench.focused(), "Name", "it is not done yet");
    bench.done(|group| {
        let photos = group.channels.iter_mut().find(|c| c.id == "photos");
        photos.expect("in the demo").name = "pictures".into();
    });
    assert!(!bench.has("Name"));
    assert_eq!(bench.focused(), "Rename pictures");
}

#[test]
fn a_name_that_was_not_changed_closes_without_asking_the_server() {
    let mut bench = group_settings("overview");
    bench.focus_and_enter("Rename");
    bench.key(Key::Enter);
    bench.settle();
    assert!(bench.groups().sent().is_empty());
    assert_eq!(bench.focused(), "Rename");
    // An empty name can't be saved, and says nothing by itself.
    bench.key(Key::Enter);
    bench.settle();
    bench.write(" ");
    assert!(bench.moving, "the button follows at once");
    bench.settle();
    assert!(!bench.get("Save").enabled);
    bench.key(Key::Enter);
    bench.settle();
    assert!(bench.groups().sent().is_empty());
    assert_eq!(bench.focused(), "Name");
    bench.click("Cancel");
    bench.settle();
    assert!(bench.has("Rename") && !bench.has("Name"));
}

#[test]
fn escape_closes_a_name_before_it_leaves_the_settings() {
    let mut bench = group_settings("channels");
    bench.focus_and_enter("Rename photos");
    bench.write("never mind");
    bench.key(Key::Escape);
    bench.settle();
    assert_eq!(bench.section(), Some(Section::Channels));
    assert!(!bench.has("Name"));
    assert_eq!(bench.focused(), "Rename photos");
    bench.key(Key::Escape);
    bench.settle();
    assert_eq!(bench.section(), None);
}

#[test]
fn a_refused_name_says_why_below_its_field_until_it_is_edited() {
    let why = "There is already a channel with this name.";
    let mut bench = group_settings("channels");
    for (open, field) in [
        ("Rename photos", "Name"),
        ("Add a text channel", "Add a text channel"),
    ] {
        bench.focus_and_enter(open);
        bench.write("general");
        bench.key(Key::Enter);
        bench.settle();
        bench.groups().answer(Err(GroupError::Conflict));
        bench.settle();
        assert_eq!(bench.get(field).description.as_deref(), Some(why));
        assert_eq!(bench.focused(), field, "to correct it");
        bench.write("-2");
        bench.settle();
        assert_eq!(bench.draft(field), "general-2");
        assert_eq!(bench.get(field).description, None);
        bench.key(Key::Escape);
        bench.settle();
        if bench.section().is_none() {
            bench.scene("groups.settings-channels");
        }
    }
}

#[test]
fn a_name_the_server_takes_later_leaves_the_keyboard_where_it_went() {
    let mut bench = group_settings("channels");
    bench.focus_and_enter("Rename photos");
    bench.write("pictures");
    bench.key(Key::Enter);
    bench.settle();
    bench.click_in(Part::Sidebar, "Members");
    let there = bench.focused().to_owned();
    bench.done(|group| {
        let photos = group.channels.iter_mut().find(|c| c.id == "photos");
        photos.expect("in the demo").name = "pictures".into();
    });
    assert_eq!(bench.focused(), there);
    bench.click_in(Part::Sidebar, "Channels");
    assert_ne!(bench.focused(), "Rename pictures");
}

#[test]
fn invitations_are_made_and_copied_without_the_mouse() {
    let mut bench = group_settings("invitations-none");
    assert!(bench.has("Send each friend a link of their own."));
    let server = bench.state().store.settings.signaling_server.clone();
    let expires_at = dates::now().unix_timestamp() as u64 + 86_400;
    for (id, button, seconds) in [
        ("first", "Create and copy", 86_400),
        ("second", "Create another", 3_600),
    ] {
        if seconds == 3_600 {
            bench.focus_and_enter("1 hour");
        }
        bench.focus_and_enter(button);
        let create = GroupCommand::CreateInvite {
            group_id: "crew".into(),
            ttl_seconds: seconds,
        };
        assert_eq!(bench.groups().sent(), [create]);
        let mut groups = bench.groups().roster().to_vec();
        let id = id.to_owned();
        let invite_id = id.clone();
        groups[0].invites.push(GroupInvite { id, expires_at });
        let token = format!("0123456789abcdef0123456789{invite_id:a<6}");
        let link = format!("{server}/join#{token}");
        let created = GroupReply::InviteCreated {
            groups,
            invite_id,
            token,
        };
        bench.groups().answer(Ok(created));
        bench.settle();
        // The button said so.
        assert_eq!(bench.copied(), Some(&*link));
        assert!(bench.has(&link));
        let until = dates::moment(expires_at).expect("a time");
        bench.text(&format!(
            "Copied. Works once, for one person, until {until}. Whoever opens it sees the name \
             of the group."
        ));
        // Enter once more would make another one.
        assert_eq!(bench.focused(), "Copy link");
        bench.key(Key::Enter);
        bench.settle();
        assert_eq!(bench.focused(), "Copied", "again");
    }
    bench.assert_no_id_clash();
}

#[test]
fn an_invitation_of_a_server_without_links_is_a_code_and_says_where_it_goes() {
    let mut bench = group_settings("invitations-old-server");
    let code = "0b6e746969f748158a8602d8347f951b";
    assert!(bench.has("Send each friend a code of their own."));
    assert!(bench.has(code) && !bench.has("Copy link"));
    bench.click("Copy code");
    assert_eq!(bench.copied(), Some(code));
    let server = bench.state().store.settings.signaling_server.clone();
    let mut said = bench.seen().map(|seen| seen.name.as_str());
    let said = said.find(|name| name.starts_with("Copied. Works once"));
    assert!(said.expect("what it is for").ends_with(&format!(
        "This server can't open links yet. On {server}, your friend chooses Add a group and \
         enters this code."
    )));
}

#[test]
fn a_row_that_is_answered_passes_the_keyboard_to_the_next_one() {
    let mut bench = group_settings("banned-many");
    let people = bench.rows("Unban ");
    for (name, next) in [(&*people[0], &*people[1]), (&people[1], &people[2])] {
        bench.focus_and_enter(name);
        let command = bench.groups().sent().pop();
        let Some(GroupCommand::Unban { code, .. }) = command else {
            panic!("{command:?}");
        };
        assert_eq!(bench.focused(), name, "it is not done yet");
        bench.done(|group| group.bans.retain(|banned| *banned != code));
        assert!(!bench.has(name));
        assert_eq!(bench.focused(), next);
    }
}

#[test]
fn a_revoked_invitation_passes_the_keyboard_to_the_next_one() {
    let mut bench = group_settings("invitations-many");
    let rows = bench.rows("Revoke the invitation");
    bench.focus_and_enter(&rows[1]);
    assert_eq!(bench.focused(), "Cancel");
    bench.key(Key::Escape);
    bench.settle();
    assert_eq!(bench.focused(), rows[1]);
    bench.key(Key::Enter);
    bench.settle();
    bench.focus_and_enter("Revoke invitation");
    let command = bench.groups().sent().pop();
    let Some(GroupCommand::RevokeInvite { invite_id, .. }) = command else {
        panic!("{command:?}");
    };
    bench.done(|group| group.invites.retain(|invite| invite.id != invite_id));
    assert!(!bench.has(&rows[1]) && !bench.has("Revoke invitation"));
    assert_eq!(bench.focused(), rows[2]);
}

#[test]
fn a_member_with_another_role_keeps_the_keyboard() {
    let mut bench = group_settings("members");
    for (role, item, yes) in [
        (GroupRole::Moderator, "Make moderator", "Make moderator"),
        (GroupRole::Member, "Remove as moderator", "Remove moderator"),
    ] {
        bench.focus_and_enter("More for Dan Reyes");
        bench.focus_and_enter(item);
        bench.focus_and_enter(yes);
        let command = bench.groups().sent().pop();
        let Some(GroupCommand::SetRole { code, .. }) = command else {
            panic!("{command:?}");
        };
        bench.done(|group| {
            let dan = group.members.iter_mut().find(|member| member.code == code);
            dan.expect("in the demo").role = role;
        });
        // Not on somebody else's button, where Enter would open a menu about them.
        assert_eq!(bench.focused(), "More for Dan Reyes");
    }
}

#[test]
fn an_invitation_that_is_no_longer_new_keeps_the_keyboard() {
    let mut bench = group_settings("invitations");
    let new = bench.get("New").rect.center().y;
    let beside =
        |seen: &&Seen| seen.name.starts_with("Revoke") && seen.rect.y_range().contains(new);
    let revoke = bench.seen().find(beside).expect("a button").name.clone();
    bench.focus(&revoke);
    bench.settle();
    // The page may not keep the code then.
    bench.groups().lose_connection(std::time::Instant::now());
    bench.settle();
    assert!(!bench.has("Copy link") && !bench.has("New"));
    assert_eq!(bench.focused(), revoke);
}

#[test]
fn the_section_that_is_open_is_in_view_in_the_smallest_window() {
    let mut bench = window(SMALL);
    for section in SettingsSection::all() {
        let other = match section {
            SettingsSection::Profile => "about",
            _ => "profile",
        };
        bench.scene(other);
        bench.state().open_settings(section);
        bench.settle();
        let words = bench.texts();
        let row = words.iter().find(|(text, rect, _)| {
            text == section.label() && (64.0..304.0).contains(&rect.center().x)
        });
        let (_, rect, view) = row.expect("a row of the sidebar");
        assert!(view.contains_rect(*rect), "{}", section.label());
    }
}

#[test]
fn a_code_to_block_is_checked_where_it_is_typed() {
    let mut bench = window(NORMAL);
    bench.scene("privacy");
    // Whom you blocked decides who is in the groups, so they are read again.
    let groups = bench.groups().roster().to_vec();
    bench.groups().answer(Ok(GroupReply::Snapshot { groups }));
    let field = "Friend code to block";
    let own = bench.state().store.identity.as_ref();
    let own = own.expect("made for this").friend_code();
    for (typed, wrong) in [
        (&own, "That is your own code."),
        (&Person::Ade.code(), "You already blocked them."),
        (&"clr-ABCD".to_owned(), ""),
    ] {
        bench.replace(field, typed);
        assert_eq!(bench.below(field), wrong, "{typed}");
        assert!(!bench.get("Block").enabled);
        bench.key(Key::Enter);
        bench.settle();
        assert!(bench.groups().sent().is_empty());
        assert_eq!(bench.draft(field), *typed);
    }
    let code = Person::Tomas.code();
    bench.replace(field, &code.to_lowercase());
    assert!(bench.get("Block").enabled);
    bench.key(Key::Enter);
    bench.settle();
    assert!(bench.groups().sent().is_empty(), "it asks first");
    bench.answer_question("Block Tomás Ito?", "Block");
    let block = GroupCommand::Block { code: code.clone() };
    assert_eq!(bench.groups().sent(), [block]);
    bench.groups().answer(Ok(GroupReply::Blocks {
        codes: vec![Person::Jules.code(), code],
        names: None,
    }));
    bench.settle();
    assert_eq!(bench.draft(field), "");
    assert!(bench.has("Tomás Ito") && !bench.has("Block Tomás Ito?"));
    bench.assert_no_id_clash();
}

/// What the server hands out for one more device, and what the field takes.
const DEVICE_CODE: &str = "K7QM4RTX9P";
const CODE_FIELD: &str = "Code from the other device";

#[test]
fn another_device_gets_a_code_and_is_named_once_it_used_that() {
    for size in [NORMAL, SMALL] {
        let mut bench = window(size);
        bench.scene("linked-devices.devices-none");
        bench.assert_plain_words();
        bench.focus_and_enter("Link a device");
        assert_eq!(bench.groups().sent(), [GroupCommand::IssueDeviceLink]);
        assert!(bench.has("Making a code") && !bench.get("Copy link").enabled);
        bench.answer_with_a_device_code();
        bench.assert_plain_words();
        // All of it at once, without scrolling.
        let window = Rect::from_min_size(egui::Pos2::ZERO, size);
        let sheet = bench.get_as(Role::Dialog, "Link a device").rect;
        assert!(window.contains_rect(sheet), "{sheet:?}");
        let picture = bench.get("QR code for linking a device").rect;
        let code = bench.get("K7QM4-RTX9P").rect;
        assert!(picture.width() >= 200.0 && picture.bottom() < code.top());
        for sentence in [
            "On a phone, scan this with the camera.",
            "On a computer, open Clarity Share there, go to Settings, Linked devices, and enter \
             the code.",
            "It works once, for 10 minutes.",
            "That device can read your direct messages and do everything you can in your groups. \
             You can remove it here at any time.",
        ] {
            assert!(sheet.contains_rect(bench.text(sentence)), "{sentence}");
        }
        bench.focus_and_enter("Copy link");
        let server = bench.state().store.settings.signaling_server.clone();
        let link = format!("{server}/link#{DEVICE_CODE}");
        assert_eq!(bench.copied(), Some(link.as_str()));
        // It is still there after another look at the page, and none is wasted.
        bench.key(Key::Escape);
        bench.settle();
        assert!(!bench.has("K7QM4-RTX9P"));
        assert_eq!(bench.focused(), "Link a device");
        bench.key(Key::Enter);
        bench.settle();
        assert!(bench.has("K7QM4-RTX9P") && bench.groups().sent().is_empty());
        // The app asks every few seconds. Here somebody else does.
        bench.groups().issue(GroupCommand::ListDevices);
        bench.settle();
        let used = clarity_protocol::DeviceLink {
            id: "code".into(),
            used_by: Some(device_key(0)),
        };
        let found = devices(&["Pixel 9, Chrome"], Some(used));
        bench.groups().answer(Ok(found));
        bench.settle();
        assert!(bench.has("Pixel 9, Chrome is linked."));
        assert!(!bench.has("K7QM4-RTX9P"));
        assert_eq!(bench.focused(), "Done");
        bench.key(Key::Enter);
        bench.settle();
        let device = bench.get("Pixel 9, Chrome").clone();
        let code = clarity_protocol::code::encode(&[11; 32]);
        assert_eq!(device.description, Some(code));
        bench.assert_no_id_clash();
    }
}

#[test]
fn a_code_that_is_over_or_never_came_is_asked_for_again_with_enter() {
    for (scene, said, again) in [
        ("over", "This code no longer works.", "New code"),
        (
            "failed",
            "Too many tries. Wait a minute, then try again.",
            "Try again",
        ),
    ] {
        let mut bench = window(NORMAL);
        bench.scene(&format!("linked-devices.devices-sheet-{scene}"));
        assert!(bench.has(said), "{:?}", bench.names());
        assert!(!bench.has("QR code for linking a device"));
        bench.focus_and_enter(again);
        assert_eq!(bench.groups().sent(), [GroupCommand::IssueDeviceLink]);
        assert!(bench.has("Making a code") && !bench.has(again));
        bench.answer_with_a_device_code();
        assert_eq!(bench.focused(), "Copy link", "the keyboard goes on there");
    }
}

#[test]
fn a_device_is_removed_by_its_name_after_a_yes() {
    let mut bench = window(NORMAL);
    bench.scene("linked-devices");
    let [pixel, unnamed] = [11, 12].map(|n| clarity_protocol::code::encode(&[n; 32]));
    let rows = bench.rows("Remove ");
    assert_eq!(
        rows,
        ["Remove Pixel 9, Chrome", &format!("Remove {unnamed}")]
    );
    bench.click("Remove Pixel 9, Chrome");
    bench.settle();
    assert!(bench.has(&format!(
        "Its friend code is {pixel}. It loses access to your groups and direct messages at once."
    )));
    bench.answer_question("Remove Pixel 9, Chrome?", "Remove device");
    let remove = GroupCommand::RevokeDevice {
        public_key: device_key(0),
    };
    assert_eq!(bench.groups().sent(), [remove]);
    let left = GroupReply::Devices {
        public_keys: vec![device_key(1)],
        names: Some(vec![]),
        link: None,
    };
    bench.groups().answer(Ok(left));
    bench.settle();
    assert_eq!(bench.rows("Remove "), [format!("Remove {unnamed}")]);
    assert!(!bench.has("Remove Pixel 9, Chrome?"));
}

#[test]
fn no_more_devices_than_the_server_lets_in_can_be_linked() {
    let mut bench = window(NORMAL);
    bench.scene("linked-devices.devices-full");
    assert!(bench.has("You can't link more devices"));
    assert!(!bench.get("Link a device").enabled);
    // Without a group there is nothing to share.
    bench.scene("linked-devices.devices-new");
    assert!(!bench.has("Link a device"));
    assert!(bench.has(CODE_FIELD));
}

#[test]
fn a_server_that_knows_no_codes_says_so_and_offers_none() {
    let mut bench = window(NORMAL);
    bench.scene("linked-devices.devices-old-server");
    bench.text("This server can't link devices with a code yet. Whoever runs it can update it.");
    assert!(!bench.has("Link a device") && !bench.has(CODE_FIELD));
    assert_eq!(bench.rows("Remove ").len(), 2, "that goes on working");
}

#[test]
fn a_code_that_was_typed_links_this_device() {
    let mut bench = window(NORMAL);
    bench.scene("linked-devices.devices-new");
    bench.assert_plain_words();
    assert!(!bench.get("Link this device").enabled);
    bench.click(CODE_FIELD);
    for (typed, why) in [
        (
            "K7QM4",
            "That isn't the whole code. It looks like K7QM4-RTX9P.",
        ),
        (
            "clr-ABCD-EFGH",
            "This is a friend code. The other device shows its code under Linked devices.",
        ),
    ] {
        bench.replace(CODE_FIELD, typed);
        assert_eq!(bench.below(CODE_FIELD), "", "nobody asked yet");
        bench.key(Key::Enter);
        bench.settle();
        assert_eq!(bench.below(CODE_FIELD), why);
        assert_eq!(bench.focused(), CODE_FIELD, "to correct it");
    }
    bench.write("X");
    bench.settle();
    assert_eq!(bench.below(CODE_FIELD), "", "it is another text now");
    bench.replace(CODE_FIELD, "k7qm4 rtx9p");
    bench.key(Key::Enter);
    bench.settle();
    // The server says no. The text stays for the next try.
    bench.groups().answer_device_code(Redeemed::Lost);
    bench.settle();
    let why = "The connection was lost on the way. Try again with the same code.";
    assert_eq!(bench.below(CODE_FIELD), why);
    assert_eq!(bench.draft(CODE_FIELD), "k7qm4 rtx9p");
    bench.click("Link this device");
    bench.settle();
    bench.groups().answer_device_code(Redeemed::Linked {
        account: [9; 32],
        name: Some("Somebody".into()),
    });
    bench.settle();
    let linked = account_on_disk(&mut bench).expect("it is kept");
    assert_eq!(linked.account, group_creator_key([9; 32]));
    assert_eq!(bench.own_name(), "Sam", "this device has a name already");
}

#[test]
fn a_link_from_another_device_asks_before_it_links_this_one() {
    let title = "Use your groups on this device?";
    let ways: [(&str, Way); 4] = [
        ("Join with a link or code", |b| {
            b.click_in(Part::Page, "Join with a link or code");
        }),
        ("Add a group", |b| b.click_in(Part::Rail, "Add a group")),
        ("the search", |b| b.keys(Modifiers::COMMAND, Key::K)),
        ("Linked devices", |b| {
            b.scene("linked-devices");
            b.click(CODE_FIELD);
        }),
    ];
    for (from, open) in ways {
        let mut bench = window(NORMAL);
        open(&mut bench);
        let server = bench.state().store.settings.signaling_server.clone();
        bench.write(&format!("{server}/link#{DEVICE_CODE}"));
        bench.key(Key::Enter);
        bench.settle();
        // Whoever is on that page has asked for it.
        let asks = from != "Linked devices";
        assert_eq!(bench.has(title), asks, "{from}: {:?}", bench.names());
        if asks {
            assert_eq!(bench.groups().linked_account(), None);
            // One Enter too many does not link anything.
            assert_eq!(bench.focused(), "Not now", "{from}");
            bench.key(Key::Enter);
            bench.settle();
            assert!(!bench.has(title), "{from}");
            assert_eq!(bench.groups().linked_account(), None);
            bench.groups().offer_device_code(DEVICE_CODE.into());
            bench.settle();
            bench.assert_plain_words();
            bench.answer_question(title, "Link this device");
            // The server may have done it by now, so nobody is told otherwise.
            assert!(!bench.get("Not now").enabled);
            bench.key(Key::Escape);
            bench.settle();
            assert!(bench.has(title), "{from}");
        }
        bench.groups().answer_device_code(Redeemed::Linked {
            account: [9; 32],
            name: None,
        });
        bench.settle();
        assert!(!bench.has(title));
        let linked = account_on_disk(&mut bench).expect("it is kept");
        assert_eq!(linked.account, group_creator_key([9; 32]));
    }
}

/// A new device whose owner has pasted the link of the other one, and nothing
/// else.
fn new_device() -> Bench<Window> {
    let mut bench = window(SMALL);
    bench.scene("onboarding");
    bench.state().store.identity = None;
    bench.settle();
    bench.click(FIRST_LINK);
    bench.write(&format!("https://friends.example/link#{DEVICE_CODE}"));
    bench.key(Key::Enter);
    bench.settle();
    bench
}

/// What a new device asks for first, and where a link goes.
const FIRST_QUESTION: &str = "What should we call you?";
const FIRST_LINK: &str = "Invitation link or server address";

#[test]
fn a_new_device_needs_nothing_but_the_link_of_the_other_one() {
    let mut bench = new_device();
    bench.answer_question("Use your groups on this device?", "Link this device");
    let identity = bench.state().store.identity.as_ref();
    let device = crate::state::device_name(identity.expect("made for the link"));
    assert_eq!(device, crate::state::KIND_OF_DEVICE);
    bench.groups().answer_device_code(Redeemed::Linked {
        account: [9; 32],
        name: Some("Mara".into()),
    });
    bench.settle();
    assert_eq!(bench.own_name(), "Mara", "it is the same person");
    assert!(bench.state().on_screen(Screen::Home));
    let linked = account_on_disk(&mut bench).expect("it is kept");
    assert_eq!(linked.server, "https://friends.example");
}

#[test]
fn a_new_device_that_got_no_name_asks_for_one_also_after_a_restart() {
    let over = Redeemed::Refused(GroupError::InvalidInvite);
    let unnamed = Redeemed::Linked {
        account: [9; 32],
        name: None,
    };
    // Turned down, a code that is over, and a device without a name.
    for (answer, linked) in [(None, false), (Some(over), false), (Some(unnamed), true)] {
        let mut bench = new_device();
        if let Some(answer) = answer {
            bench.click("Link this device");
            bench.groups().answer_device_code(answer);
            bench.settle();
            if !linked {
                assert_eq!(bench.focused(), "Enter another code");
                bench.key(Key::Enter);
            }
        } else {
            bench.click("Not now");
        }
        bench.settle();
        let identity = bench.state().store.identity.as_ref();
        let code = identity.expect("made for the link").friend_code();
        let store = Store::open_in(bench.state().store.dir()).expect("the same profile");
        for bench in [&mut bench, &mut opened(SMALL, store, None)] {
            assert!(bench.has(FIRST_QUESTION), "{:?}", bench.names());
            assert_eq!(bench.draft(FIRST_LINK), "", "it has been used");
            assert_eq!(bench.groups().linked_account().is_some(), linked);
        }
        // Another link would go the same way.
        let link = AppLink::parse(&format!("https://friends.example/link#{DEVICE_CODE}"));
        let link = link.expect("a whole link");
        assert_eq!(bench.state().opened(link.clone()), None);
        bench.settle();
        assert_eq!(bench.state().link_draft, link.to_string());
        bench.state().link_draft.clear();
        bench.replace("Your name", "Robin");
        bench.key(Key::Enter);
        bench.settle();
        // Somebody may have the code of this device by now.
        assert!(bench.has("Welcome, Robin"), "{:?}", bench.names());
        bench.click("Copy friend code");
        assert_eq!(bench.copied(), Some(code.as_str()));
        assert_eq!(account_on_disk(&mut bench).is_some(), linked);
        let store = Store::open_in(bench.state().store.dir()).expect("the same profile");
        assert!(opened(SMALL, store, None).state().on_screen(Screen::Home));
    }
}

#[test]
fn a_linked_device_moves_on_to_a_third_one() {
    let mut bench = window(NORMAL);
    bench.scene("groups.device-code-linked");
    let about = "This device already uses the groups of another device. A code from a different \
                 one replaces them.";
    assert!(bench.texts().iter().any(|(text, ..)| text.contains(about)));
    bench.answer_question("Use your groups on this device?", "Link this device");
    bench.groups().answer_device_code(Redeemed::Linked {
        account: [8; 32],
        name: None,
    });
    bench.settle();
    let linked = account_on_disk(&mut bench).expect("it is kept");
    assert_eq!(linked.account, group_creator_key([8; 32]));
}

#[test]
fn a_link_from_another_device_that_is_over_makes_room_for_the_next_code() {
    let mut bench = window(NORMAL);
    bench.scene("groups.device-code-over");
    assert_eq!(bench.focused(), "Enter another code");
    bench.key(Key::Enter);
    bench.settle();
    bench.write("k7qm4 rtx9p");
    bench.key(Key::Enter);
    bench.settle();
    assert!(bench.has("Use your groups on this device?"));
    assert_eq!(bench.focused(), "Not now");
}

#[test]
fn a_link_from_another_device_names_the_draft_and_the_call_that_it_ends() {
    let mut bench = window(NORMAL);
    let ends = |bench: &mut Bench<Window>| {
        bench.groups().offer_device_code(DEVICE_CODE.into());
        bench.settle();
        let said = bench.names().join("\n");
        bench.click("Not now");
        bench.settle();
        let (draft, call) = (
            "What you were typing is cleared.",
            "Linking this device ends your call.",
        );
        [draft, call].map(|sentence| said.contains(sentence))
    };
    assert_eq!(ends(&mut bench), [false, false]);
    bench.click_in(Part::Rail, "Weekend crew, 1 new for you");
    bench.click_in(Part::Sidebar, "trail-maps");
    bench.write("half a sentence");
    assert_eq!(ends(&mut bench), [true, false]);
    bench.scene("call-away");
    assert_eq!(ends(&mut bench), [true, true]);
    assert_eq!(bench.draft("Message #trail-maps"), "half a sentence");
}

#[test]
fn the_account_code_goes_on_where_recovering_was_cut_off() {
    let mut bench = window(NORMAL);
    bench.scene("account-recovery");
    let field = "Recovery code you saved";
    let account = group_creator_key([9; 32]);
    bench.click("Show what you type");
    // This device's own account is nothing to go back to.
    let identity = bench.state().store.identity.as_ref();
    let own = group_creator_key(identity.expect("a profile").public_key());
    bench.replace(field, &own);
    bench.key(Key::Enter);
    bench.settle();
    assert_eq!(bench.groups().linked_account(), None);
    bench.click("Cancel");
    bench.settle();
    bench.replace(field, &account);
    bench.key(Key::Enter);
    bench.settle();
    assert!(!bench.has("Recover this account?"), "it has been recovered");
    assert!(bench.groups().sent().is_empty());
    let linked = account_on_disk(&mut bench).expect("it is kept");
    assert_eq!(linked.account, account);
}

#[test]
fn a_recovered_account_is_not_given_up_by_accident() {
    let mut bench = window(NORMAL);
    bench.state().store.persist_identity().expect("a new file");
    bench.scene("linked-devices.devices-recovered");
    assert!(bench.has("Uses the account you recovered") && bench.has("Link a device"));
    bench.focus_and_enter("Use this device's own groups");
    let question = "Use this device's own groups?";
    assert!(bench.has(question));
    assert_eq!(bench.focused(), "Cancel");
    bench.key(Key::Enter);
    bench.settle();
    assert!(!bench.has(question) && bench.groups().linked_account().is_some());
    // The link of another device leads here, and the app knows it from the
    // last time when the server can't be asked.
    let store = Store::open_in(bench.state().store.dir()).expect("the same profile");
    let mut bench = opened(NORMAL, store, None);
    bench.groups().offer_device_code(DEVICE_CODE.into());
    bench.settle();
    bench.answer_question(
        "This device uses an account you recovered",
        "Open Linked devices",
    );
    bench.groups().lose_connection(Instant::now());
    bench.settle();
    bench.click("Use this device's own groups");
    bench.settle();
    bench.answer_question(question, "Use own groups");
    assert_eq!(bench.groups().linked_account(), None);
}

#[test]
fn a_device_that_was_removed_comes_back_with_a_new_code_or_goes_its_own_way() {
    let ways: [Way; 2] = [
        |b| {
            b.replace(CODE_FIELD, DEVICE_CODE);
            b.key(Key::Enter);
            b.settle();
            b.groups().answer_device_code(Redeemed::Linked {
                account: [9; 32],
                name: None,
            });
        },
        |b| b.click("Use this device's own groups"),
    ];
    for (own, go) in ways.into_iter().enumerate() {
        let mut bench = window(NORMAL);
        bench.scene("linked-devices.devices-removed");
        assert!(bench.has("The other device removed this one"));
        assert!(!bench.has("Link a device") && bench.has(CODE_FIELD));
        go(&mut bench);
        bench.settle();
        assert!(!bench.has("The other device removed this one"));
        assert_eq!(bench.groups().linked_account().is_none(), own == 1);
    }
}

#[test]
fn a_device_that_was_only_let_in_sees_whose_groups_it_uses_and_nothing_it_may_not() {
    let mut bench = window(NORMAL);
    bench.scene("linked-devices.devices-linked");
    let whose = bench.get("Uses the groups of another device").clone();
    let short = clarity_protocol::code::encode(&[9; 32]);
    assert_eq!(whose.description, Some(short));
    for its in ["Link a device", CODE_FIELD] {
        assert!(!bench.has(its), "{its}");
    }
    assert!(!bench.names().iter().any(|name| name.starts_with("Remove")));
    bench.click_in(Part::Sidebar, "Account recovery");
    bench.groups().answer(Err(GroupError::Forbidden));
    bench.settle();
    assert!(!bench.has("Make a new code") && !bench.has("Recover"));
    bench.click_in(Part::Sidebar, "Linked devices");
    bench.click("Use this device's own groups");
    bench.settle();
    assert_eq!(bench.groups().linked_account(), None);
}

#[test]
fn codes_are_gone_when_their_section_closes() {
    let mut bench = window(NORMAL);
    bench.scene("account-recovery.recovery-code");
    let code = "example0".repeat(8);
    assert!(bench.has(&code) && bench.has("Copy recovery code"));
    assert!(!bench.has("Make a new code"), "first save this one");
    bench.click_in(Part::Sidebar, "Privacy");
    bench.click_in(Part::Sidebar, "Account recovery");
    assert!(!bench.has(&code) && bench.has("Make a new code"));

    let field = "Recovery code you saved";
    bench.click(field);
    bench.write("secret");
    bench.settle();
    assert_ne!(
        bench.draft(field),
        "secret",
        "nobody reads it on the screen"
    );
    bench.click("Show what you type");
    bench.settle();
    assert_eq!(bench.draft(field), "secret");
    bench.click_in(Part::Sidebar, "Profile");
    bench.click_in(Part::Sidebar, "Account recovery");
    assert_eq!(bench.draft(field), "");
    assert!(bench.has("Show what you type"));
}

#[test]
fn a_wrong_recovery_code_is_explained_where_it_was_typed() {
    let mut bench = window(NORMAL);
    bench.scene("account-recovery");
    let field = "Recovery code you saved";
    let question = "Recover this account?";
    let recover = |token: &str| GroupCommand::Recover {
        token: token.into(),
    };
    bench.click("Show what you type");
    bench.replace(field, "older");
    bench.key(Key::Enter);
    bench.settle();
    bench.answer_question(question, "Recover account");
    assert_eq!(bench.groups().sent(), [recover("older")]);
    // This says nothing about the code, so the question stays.
    bench.groups().answer(Err(GroupError::Unavailable));
    bench.settle();
    assert!(bench.has(question));
    assert_eq!(bench.below(field), "");
    bench.answer_question(question, "Recover account");
    bench.groups().answer(Err(GroupError::Forbidden));
    bench.settle();
    assert!(!bench.has(question));
    assert!(bench.below(field).starts_with("This code doesn't work."));
    // Pasting the right one replaces it.
    assert_eq!(bench.focused(), field);
    assert_eq!(bench.draft(field), "older");
    bench.write("newer");
    bench.settle();
    assert_eq!(bench.draft(field), "newer");
    assert_eq!(bench.below(field), "", "gone with the mistake");
    bench.key(Key::Enter);
    bench.settle();
    bench.answer_question(question, "Recover account");
    assert_eq!(bench.groups().sent().last(), Some(&recover("newer")));
    bench.assert_no_id_clash();
}

#[test]
fn a_recovery_code_is_made_and_put_away_without_the_mouse() {
    let mut bench = window(NORMAL);
    bench.scene("account-recovery");
    bench.focus_and_enter("Make a new code");
    assert_eq!(bench.focused(), "Make new code");
    bench.key(Key::Enter);
    bench.settle();
    let token = "example1".repeat(8);
    bench.groups().answer(Ok(GroupReply::RecoveryIssued {
        token: token.clone(),
    }));
    bench.settle();
    assert!(bench.has(&token) && !bench.has("Make a new recovery code?"));
    assert_eq!(bench.focused(), "Copy recovery code");
    bench.focus_and_enter("I saved them");
    assert!(!bench.has(&token));
    assert_eq!(bench.focused(), "Make a new code");
}

#[test]
fn whoever_recovered_an_account_goes_on_at_the_next_code_for_it() {
    // Somebody who went on to something else meanwhile stays there.
    for elsewhere in [false, true] {
        let mut bench = window(NORMAL);
        bench.scene("account-recovery");
        let groups = bench.groups().roster().to_vec();
        bench.replace("Recovery code you saved", "older");
        bench.key(Key::Enter);
        bench.settle();
        bench.focus_and_enter("Recover account");
        let public_key = group_creator_key([7; 32]);
        bench
            .groups()
            .answer(Ok(GroupReply::Recovered { public_key }));
        bench.settle();
        if elsewhere {
            bench.focus("Linked devices");
        }
        bench.groups().reconnect();
        bench.settle();
        bench.groups().answer(Ok(GroupReply::Snapshot { groups }));
        bench.settle();
        assert!(bench.has("Make a new code"));
        let next = match elsewhere {
            true => "Linked devices",
            false => "Make a new code",
        };
        assert_eq!(bench.focused(), next);
    }
}

#[test]
fn the_keyboard_goes_from_the_last_ban_to_the_title_of_the_page() {
    let mut bench = group_settings("banned");
    bench.focus_and_enter("Unban Jules Martin");
    bench.done(|crew| crew.bans.clear());
    assert!(bench.has("Nobody is banned."));
    assert!(bench.get_as(Role::Heading, "Banned").focused);
    // Nothing moves for somebody with a mouse.
    let mut bench = group_settings("banned");
    bench.click("Unban Jules Martin");
    bench.settle();
    bench.done(|crew| crew.bans.clear());
    assert_eq!(bench.focused(), "");
}

#[test]
fn the_keyboard_goes_from_the_last_other_member_to_the_title_of_the_page() {
    for (item, yes) in [
        ("Remove from group", "Remove Dan Reyes"),
        ("Ban from group", "Ban Dan Reyes"),
    ] {
        let mut bench = group_settings("members");
        let mut groups = bench.groups().roster().to_vec();
        let me = groups[0]
            .members
            .iter()
            .position(|m| m.role == GroupRole::Owner);
        let me = groups[0].members[me.expect("in the demo")].code.clone();
        let dan = |name: &Option<String>| name.as_deref() == Some("Dan Reyes");
        groups[0].members.retain(|m| m.code == me || dan(&m.name));
        bench.groups().push_roster(groups);
        bench.settle();
        bench.focus_and_enter("More for Dan Reyes");
        bench.focus_and_enter(item);
        bench.focus_and_enter(yes);
        bench.done(|crew| crew.members.retain(|m| m.code == me));
        assert!(!bench.has("More for Dan Reyes"), "{item}");
        assert!(bench.get_as(Role::Heading, "Members").focused, "{item}");
    }
}

#[test]
fn a_saved_recovery_code_makes_room_for_the_page() {
    let mut bench = window(NORMAL);
    bench.scene("account-recovery.recovery-code");
    bench.click("I saved them");
    bench.settle();
    assert!(!bench.has("Copy recovery code") && bench.has("Make a new code"));
    bench.click("Make a new code");
    bench.settle();
    assert!(
        bench.groups().sent().is_empty(),
        "the last one stops working"
    );
    bench.answer_question("Make a new recovery code?", "Make new code");
    assert_eq!(bench.groups().sent(), [GroupCommand::IssueRecovery]);
}

const UNSAVED: &str = "Your last change isn't saved, so it is gone when Clarity Share restarts.";

/// One section of the app's settings, opened from another one.
fn app_settings(section: &str) -> Bench<Window> {
    let mut bench = window(NORMAL);
    bench.scene("about");
    bench.click_in(Part::Sidebar, section);
    bench
}

impl Bench<Window> {
    fn server(&mut self) -> &str {
        &self.state().store.settings.signaling_server
    }

    /// Whether files like this one can be saved in the profile.
    fn block(&mut self, file: &str, blocked: bool) {
        let path = self.state().store.dir().join(file);
        if blocked {
            let _ = std::fs::remove_file(&path);
            std::fs::create_dir_all(path).unwrap();
        } else {
            std::fs::remove_dir(path).unwrap();
        }
    }
}

#[test]
fn a_server_address_counts_on_connect_or_enter_and_never_while_it_is_typed() {
    let mut bench = app_settings("Server and network");
    let before = bench.server().to_owned();
    bench.focus_and_enter("Change");
    assert_eq!(bench.focused(), "Server address");
    assert_eq!(bench.draft("Server address"), before);
    bench.write("clarity example");
    assert_eq!(bench.draft("Server address"), "clarity example");
    bench.key(Key::Enter);
    bench.settle();
    assert!(
        bench
            .below("Server address")
            .contains("looks like https://")
    );
    assert_eq!(bench.focused(), "Server address", "to correct it");
    bench.replace("Server address", "clarity.example/");
    assert_eq!(bench.below("Server address"), "", "gone with the mistake");
    assert_eq!(bench.server(), before);
    bench.key(Key::Enter);
    bench.settle();
    assert_eq!(bench.server(), "https://clarity.example");
    assert!(!bench.has("Server address"));
    assert_eq!(bench.focused(), "Change");
    let (_, status) = bench.state().presence_view.link.banner();
    assert!(bench.spoken().contains(&status), "how it goes");
    bench.click("Change");
    bench.settle();
    bench.write("http://127.0.0.1:4000");
    bench.settle();
    bench.click("Connect");
    bench.settle();
    assert_eq!(bench.server(), "http://127.0.0.1:4000");
}

#[test]
fn whoever_runs_the_server_copies_the_key_under_server_and_network() {
    let mut bench = app_settings("Server and network");
    let identity = bench.state().store.identity.as_ref();
    let key = group_creator_key(identity.expect("a profile").public_key());
    bench.text("They set GROUPS_CREATOR_KEY to your public key to let you create groups.");
    bench.click("Copy public key");
    assert_eq!(bench.copied(), Some(key.as_str()));
}

#[test]
fn a_half_typed_server_address_is_dropped() {
    let mut bench = app_settings("Server and network");
    let before = bench.server().to_owned();
    let mut leave = |leave: fn(&mut Bench<Window>)| {
        bench.click("Change");
        bench.settle();
        bench.write("https://other.exam");
        bench.settle();
        leave(&mut bench);
        bench.settle();
        assert_eq!(bench.server(), before);
        assert!(!bench.has("Server address"));
        bench.focused().to_owned()
    };
    leave(|bench| {
        bench.click_in(Part::Sidebar, "About");
        bench.click_in(Part::Sidebar, "Server and network");
    });
    assert_eq!(leave(|bench| bench.click("Cancel")), "Change");
    assert_eq!(leave(|bench| bench.key(Key::Escape)), "Change");
    // The next one is for the page.
    bench.key(Key::Escape);
    bench.settle();
    assert!(!bench.state().on_screen(Screen::Settings));
}

#[test]
fn a_name_is_saved_when_its_field_is_left() {
    let name = |bench: &mut Bench<Window>| {
        let identity = bench.state().store.identity.as_ref().unwrap();
        (
            identity.display_name().to_owned(),
            identity.device_name().to_owned(),
        )
    };
    let mut bench = app_settings("Profile");
    bench.replace("Display name", "Alex Rivera");
    assert_eq!(name(&mut bench).0, "Sam", "it is not done yet");
    bench.key(Key::Enter);
    assert_eq!(name(&mut bench).0, "Alex Rivera");
    bench.replace("Device name", "Laptop");
    bench.click_in(Part::Sidebar, "About");
    assert_eq!(name(&mut bench), ("Alex Rivera".into(), "Laptop".into()));
    let saved = Store::open_in(bench.state().store.dir()).unwrap();
    let saved = saved.identity.expect("saved");
    assert_eq!(saved.display_name(), "Alex Rivera");
    assert_eq!(saved.device_name(), "Laptop");
}

#[test]
fn enter_saves_a_name_and_keeps_the_cursor_in_its_field() {
    let mut bench = app_settings("Profile");
    // Groups see it without the space, so the text in the field gets shorter.
    bench.replace("Display name", "Alex ");
    bench.key(Key::Enter);
    bench.settle();
    assert_eq!(bench.own_name(), "Alex");
    assert_eq!(bench.focused(), "Display name");
    bench.write("a");
    assert_eq!(bench.draft("Display name"), "Alexa");
    bench.key(Key::Tab);
    bench.settle();
    assert_eq!(bench.own_name(), "Alexa");
    assert_eq!(bench.focused(), "Device name");
    bench.write("Laptop");
    bench.key(Key::Enter);
    bench.settle();
    assert_eq!(bench.focused(), "Device name");
}

#[test]
fn quitting_saves_the_name_that_is_being_typed() {
    let mut bench = app_settings("Profile");
    bench.replace("Display name", "Alex");
    let mut input = egui::RawInput::default();
    let window = input.viewports.entry(input.viewport_id).or_default();
    window.events.push(egui::ViewportEvent::Close);
    let ctx = egui::Context::default();
    let app = &mut bench.state.app;
    let mut output = ctx.run_ui(input, |ui| app.save_before_quitting(ui.ctx()));
    output.textures_delta.clear();
    let saved = Store::open_in(bench.state().store.dir()).unwrap();
    assert_eq!(saved.identity.expect("saved").display_name(), "Alex");
}

#[test]
fn a_friend_code_is_refused_as_a_name_and_not_kept() {
    let mut bench = app_settings("Profile");
    let why = "A friend code can't be a name.";
    for typed in ["clr-ABCD-EFGH", "clr-\u{200b}ABCD-EFGH"] {
        bench.replace("Display name", typed);
        assert_eq!(bench.below("Display name"), why);
        bench.key(Key::Enter);
        bench.settle();
        assert_eq!(bench.below("Display name"), why);
        assert_eq!(bench.own_name(), "Sam");
    }
    // What is wrong with one name doesn't keep the other.
    bench.replace("Device name", "Laptop");
    bench.key(Key::Enter);
    bench.settle();
    assert_eq!(bench.below("Display name"), why);
    let identity = bench.state().store.identity.as_ref().unwrap();
    assert_eq!(identity.device_name(), "Laptop");
    bench.click_in(Part::Sidebar, "About");
    bench.click_in(Part::Sidebar, "Profile");
    assert_eq!(bench.draft("Display name"), "Sam");
    assert_eq!(bench.below("Display name"), crate::settings::WHO_SEES_NAME);
}

#[test]
fn a_name_is_saved_the_way_groups_see_it_and_shown_like_that() {
    let mut bench = app_settings("Profile");
    for (typed, saved) in [
        ("  Alex   Rivera ", "Alex Rivera"),
        ("Al\u{202e}ex", "Alex"),
        ("Al\u{200d}ex ", "Alex"),
    ] {
        bench.replace("Display name", typed);
        bench.key(Key::Enter);
        bench.settle();
        assert_eq!(bench.own_name(), saved);
        assert_eq!(bench.draft("Display name"), saved);
    }
}

/// Groups then forget the name, with the copies in bans and blocks.
#[test]
fn a_cleared_name_gives_way_to_the_friend_code() {
    let mut bench = app_settings("Profile");
    let code = bench.state().store.identity.as_ref().unwrap().friend_code();
    assert!(bench.has("Sam") && !bench.has(&code));
    bench.focus("Display name");
    bench.keys(Modifiers::COMMAND, Key::A);
    bench.key(Key::Backspace);
    bench.settle();
    let instead = "People in your groups and rooms see your friend code instead.";
    assert_eq!(bench.below("Display name"), instead);
    assert_eq!(bench.own_name(), "Sam", "it is not done yet");
    bench.key(Key::Enter);
    bench.settle();
    assert_eq!(bench.own_name(), "");
    assert!(!bench.has("Sam") && bench.has(&code));
    assert_eq!(bench.draft("Display name"), "");
    let saved = Store::open_in(bench.state().store.dir()).unwrap();
    assert_eq!(saved.identity.expect("saved").display_name(), "");
}

#[test]
fn a_name_that_was_not_saved_stays_in_its_field_until_it_is() {
    let mut bench = app_settings("Profile");
    bench.block("identity.json", true);
    bench.replace("Display name", "Alex");
    bench.key(Key::Enter);
    bench.settle();
    assert!(bench.has("Try again"));
    // It is tried again on the way, which changes nothing here.
    bench.click_in(Part::Sidebar, "About");
    bench.click_in(Part::Sidebar, "Profile");
    assert_eq!(bench.draft("Display name"), "Alex");
    assert_eq!(bench.own_name(), "Sam");
    bench.block("identity.json", false);
    bench.click("Try again");
    bench.settle();
    assert!(!bench.has("Try again"));
    assert_eq!(bench.own_name(), "Alex");
}

#[test]
fn going_back_to_the_saved_name_leaves_nothing_to_save() {
    let mut bench = app_settings("Profile");
    bench.block("identity.json", true);
    for typed in ["Alex", "Sam"] {
        bench.replace("Display name", typed);
        bench.key(Key::Enter);
        bench.settle();
        assert_eq!(bench.has("Try again"), typed == "Alex");
    }
}

#[test]
fn an_account_that_was_not_remembered_says_so_until_it_is() {
    let mut bench = app_settings("Linked devices");
    bench.block("settings.json", true);
    bench.groups().use_account(Some([9; 32]));
    bench.settle();
    assert!(bench.has(UNSAVED));
    bench.block("settings.json", false);
    bench.click("Try again");
    bench.settle();
    assert!(!bench.has(UNSAVED));
    assert!(account_on_disk(&mut bench).is_some());
}

#[test]
fn home_says_that_a_friend_accepted_there_was_not_saved() {
    let mut bench = window(NORMAL);
    bench.scene("home");
    bench.block("contacts.json", true);
    bench.click("Accept Jules Martin");
    bench.settle();
    assert!(bench.has(UNSAVED));
    bench.block("contacts.json", false);
    bench.click("Try again");
    bench.settle();
    assert!(!bench.has(UNSAVED));
    let state = bench.state();
    let saved = Store::open_in(state.store.dir()).unwrap();
    let friends = |store: &Store| store.contacts.iter().count();
    assert_eq!(friends(&saved), friends(&state.store));
}

#[test]
fn a_setting_that_was_not_saved_says_so_on_every_page_until_it_is() {
    let mut bench = app_settings("Server and network");
    let relay = "Always relay through my server";
    bench.block("settings.json", true);
    bench.focus_and_enter(relay);
    assert!(
        bench.state().store.settings.always_relay,
        "it counts anyway"
    );
    assert_eq!(bench.focused(), relay, "the banner moves no focus");
    for section in ["Notifications", "Screen sharing", "Server and network"] {
        assert!(bench.has(UNSAVED));
        bench.click_in(Part::Sidebar, section);
    }
    bench.block("settings.json", false);
    bench.click("Try again");
    bench.settle();
    assert!(!bench.has(UNSAVED));
    let saved = Store::open_in(bench.state().store.dir()).unwrap();
    assert!(saved.settings.always_relay);
}

#[cfg(windows)]
#[test]
fn picking_another_sound_dismisses_a_loading_preview() {
    use crate::notification_sound::{self, Alert, Cue};
    let mut bench = app_settings("Notifications");
    let app = &mut bench.state.app;
    notification_sound::sync(&mut app.state, &app.groups);
    let state = &mut app.state;
    let _pending = state
        .tray
        .sounds
        .request(
            Alert::Preview(state.settings.preview),
            std::time::Instant::now(),
        )
        .expect("ready for a preview");
    let loading = |bench: &Bench<Window>| {
        bench.seen().any(|row| {
            row.name == "Notification sounds"
                && row.description.as_deref() == Some("Loading preview…")
        })
    };
    bench.settle();
    assert!(loading(&bench));
    assert!(!bench.get("Preview").enabled);
    bench.focus_and_enter("Sound to preview");
    bench.focus_and_enter("Viewer joined");
    bench.settle();
    assert_eq!(bench.state().settings.preview, Cue::Watch);
    assert!(!loading(&bench));
    assert!(bench.get("Preview").enabled);
}

#[cfg(windows)]
#[test]
fn notification_sound_levels_persist_without_changing_which_notices_arrive() {
    use clarity_identity::{GroupAlerts, NotificationSounds};
    let mut bench = app_settings("Notifications");
    let (tray, said) = crate::tray::Tray::overheard();
    bench.state().tray = tray;
    bench.state().set_group_alerts(GroupAlerts::Quiet);
    bench.settle();
    assert_eq!(bench.get("Soft").on, Some(true));
    assert!(bench.get("Preview").enabled);
    bench.focus_and_enter("Normal");
    assert_eq!(bench.get("Normal").on, Some(true));
    let saved = Store::open_in(bench.state().store.dir()).unwrap().settings;
    assert_eq!(saved.notification_sounds, NotificationSounds::Normal);
    assert_eq!(saved.group_alerts, GroupAlerts::Quiet);
    bench.click("Preview");
    bench.settle();
    assert!(bench.state().tray.sounds.busy());
    assert!(!bench.get("Preview").enabled);
    assert!(said().is_empty(), "preview never posts a notice");
    bench.click("Off");
    bench.settle();
    assert_eq!(bench.get("Off").on, Some(true));
    assert!(!bench.state().tray.sounds.busy());
    assert!(!bench.get("Preview").enabled);
    let saved = Store::open_in(bench.state().store.dir()).unwrap().settings;
    assert_eq!(saved.notification_sounds, NotificationSounds::Off);
    assert_eq!(saved.group_alerts, GroupAlerts::Quiet);
    assert!(saved.notify_requests);
    bench.state.app.tell(Notice::Request);
    assert_eq!(said(), [Notice::Request.words()]);
    assert!(!bench.state().tray.sounds.busy());
    bench.click("Soft");
    bench.settle();
    assert!(bench.get("Preview").enabled);
    bench.state.app.tell(Notice::Request);
    assert!(bench.state().tray.sounds.busy());
    assert_eq!(said(), [Notice::Request.words()]);
}

#[test]
fn paused_notifications_are_resumed_or_turned_off() {
    use clarity_identity::GroupAlerts::{Enabled, Off, Quiet};
    let mut bench = app_settings("Notifications");
    let mut after = |before, control: &str| {
        bench.state().set_group_alerts(before);
        bench.settle();
        assert_eq!(bench.has("Pause"), before == Enabled);
        assert_eq!(bench.has("Resume"), before == Quiet);
        assert_eq!(bench.get("New messages").on, Some(before != Off));
        bench.click(control);
        bench.settle();
        bench.state().store.settings.group_alerts
    };
    assert_eq!(after(Off, "New messages"), Enabled);
    assert_eq!(after(Enabled, "New messages"), Off);
    assert_eq!(after(Enabled, "Pause"), Quiet);
    assert_eq!(after(Quiet, "Resume"), Enabled);
    assert_eq!(after(Quiet, "New messages"), Off);
}

#[test]
fn trouble_with_notifications_stands_below_the_switch_while_it_is_on() {
    use clarity_identity::GroupAlerts::{Enabled, Off};
    const TROUBLE: &str = "The connection for notifications dropped. Trying again…";
    let mut bench = window(NORMAL);
    bench.scene("groups.alerts-trouble.notifications");
    for (mode, shown) in [(Enabled, true), (Off, false)] {
        bench.state().set_group_alerts(mode);
        bench.settle();
        assert_eq!(bench.has(TROUBLE), shown, "{mode:?}: {:?}", bench.names());
    }
}

#[test]
fn the_zoom_says_when_the_window_has_no_room_for_it() {
    let mut bench = app_settings("Appearance");
    let keys = "Ctrl and +, − or 0 change it anywhere.";
    bench.text(keys);
    bench.size = egui::vec2(940.0, 600.0);
    bench.focus_and_enter("Zoom");
    bench.focus_and_enter("125%");
    bench.settle();
    bench.text("This window has room for 100%. Make it larger for more.");
    assert_eq!(bench.get("Zoom").value.as_deref(), Some("125%"));
    assert_eq!(crate::main_window::shown(&bench.ctx), 100);
    // The choice waits for the room.
    bench.size = NORMAL;
    bench.settle();
    bench.text(keys);
    assert_eq!(crate::main_window::shown(&bench.ctx), 125);
}

#[test]
fn the_channel_bell_can_silence_a_whole_group_locally_without_changing_channel_choices() {
    let mut bench = window(NORMAL);
    bench.scene("groups.general");
    let channels = bench.groups().roster()[0].channels.clone();
    for (label, description) in [
        (
            "Mute group on this device",
            "This group is muted on this device",
        ),
        ("Unmute group on this device", "All messages"),
    ] {
        bench.click("Notifications");
        bench.settle();
        bench.click(label);
        bench.settle();
        assert_eq!(
            bench.get("Notifications").description.as_deref(),
            Some(description)
        );
        assert_eq!(bench.groups().roster()[0].channels, channels);
        assert!(bench.groups().sent().is_empty());
    }
}

#[cfg(windows)]
#[test]
fn group_and_voice_mutes_apply_to_the_current_call_independently() {
    use crate::notification_sound::CallEvent;
    let mut bench = window(NORMAL);
    bench.scene("groups.call-sharing.notifications");
    let id = bench.groups().call_status().unwrap().id;
    let audible = |bench: &mut Bench<Window>| {
        let app = &bench.state.app;
        app.groups
            .call_alerts(id, CallEvent::Joined, &app.state.store.settings)
    };
    assert!(audible(&mut bench));
    for (control, allowed) in [
        ("Mute alerts in Lounge", false),
        ("Mute Weekend crew", false),
        ("Mute alerts in Lounge", false),
        ("Mute Weekend crew", true),
    ] {
        bench.focus_and_enter(control);
        assert_eq!(audible(&mut bench), allowed);
        assert_eq!(bench.groups().call_status().unwrap().id, id);
    }
}

#[cfg(windows)]
#[test]
fn notification_rules_are_saved_without_affecting_chat_or_call_audio() {
    use clarity_identity::GroupAlerts;
    let mut bench = app_settings("Notifications");
    let (tray, said) = crate::tray::Tray::overheard();
    bench.state().tray = tray;
    bench.state().set_group_alerts(GroupAlerts::Enabled);
    bench.settle();
    let before = bench.state().store.settings.audio.clone();
    bench.focus_and_enter("Sound to preview");
    bench.focus_and_enter("Viewer joined");
    assert_eq!(
        bench.state().settings.preview,
        crate::notification_sound::Cue::Watch
    );
    assert!(!bench.state().tray.sounds.busy());
    for label in [
        "Play message sounds",
        "Include room chat",
        "Somebody joins or leaves my call",
        "Shared screens in my call",
        "Somebody starts or stops watching my screen",
        "Mute Weekend crew",
        "Mute alerts in Lounge",
    ] {
        let was = bench.get(label).on.unwrap();
        bench.focus_and_enter(label);
        assert_eq!(bench.get(label).on, Some(!was), "{label}");
    }
    let saved = Store::open_in(bench.state().store.dir()).unwrap().settings;
    assert_eq!(
        saved.notification_rules,
        bench.state().store.settings.notification_rules
    );
    let rules = &saved.notification_rules;
    assert!(!rules.message_sound && !rules.room_chat);
    assert!(!rules.call_members && !rules.shared_screens && !rules.audience);
    assert_eq!(saved.audio, before);
    assert_eq!(saved.group_alerts, GroupAlerts::Enabled);
    assert!(bench.groups().sent().is_empty());
    for notice in [Notice::Messages, Notice::RoomChat] {
        bench.state.app.tell(notice);
        assert!(!bench.state().tray.sounds.busy());
        assert_eq!(said(), [notice.words()]);
    }
    bench.focus_and_enter("Mute Weekend crew");
    assert_eq!(bench.get("Mute alerts in Lounge").on, Some(true));
    assert_eq!(bench.get("#general").value.as_deref(), Some("All messages"));
}

#[test]
fn every_conversation_has_its_choice_of_notifications_in_the_settings() {
    let mut bench = app_settings("Notifications");
    // As the server has them, without requests and conversations that ended.
    let choices = |bench: &Bench<Window>| -> Vec<String> {
        let boxes = bench
            .seen()
            .filter(|seen| seen.role == Role::ComboBox && seen.name != "Sound to preview");
        let row = |seen: &Seen| format!("{}: {}", seen.name, seen.value.as_deref().unwrap());
        boxes.map(row).collect()
    };
    let before = [
        "#general: All messages",
        "#trail-maps: All messages",
        "#photos: Muted",
        "#cabin-weekend-in-september-planning: Mentions only",
        "#announcements: All messages",
        "#design-review: All messages",
        "Mara Kovács: All messages",
    ];
    assert_eq!(choices(&bench), before);
    let mute = |bench: &mut Bench<Window>| {
        bench.focus_and_enter("#general");
        bench.focus_and_enter("Muted");
    };
    // Only the server keeps the choice, so it stands there once the server has it.
    mute(&mut bench);
    assert_eq!(choices(&bench), before);
    bench.groups().answer(Err(GroupError::Unavailable));
    bench.settle();
    let sentence = "Can't reach the server. Try again.";
    assert!(bench.get_as(Role::Alert, sentence).rect.top() < bench.get("#trail-maps").rect.top());
    assert_eq!(choices(&bench), before);
    mute(&mut bench);
    let groups = bench.groups().roster().to_vec();
    let command = GroupCommand::SetNotifications {
        group_id: groups[0].id.clone(),
        channel_id: groups[0].channels[0].id.clone(),
        mode: NotificationMode::Muted,
    };
    assert_eq!(bench.groups().sent().last(), Some(&command));
    bench.done(|crew| crew.channels[0].notification_mode = Some(NotificationMode::Muted));
    assert_eq!(choices(&bench)[0], "#general: Muted");
    assert!(!bench.has(sentence));
    assert_eq!(bench.focused(), "#general");
}

#[test]
fn groups_with_the_same_name_keep_their_notifications_apart() {
    let mut bench = app_settings("Notifications");
    let mut groups = bench.groups().roster().to_vec();
    // One card on this page has the same title, too.
    for group in &mut groups[..2] {
        group.name = "Rooms".into();
    }
    let (group_id, channel) = (groups[1].id.clone(), groups[1].channels[0].clone());
    bench.groups().push_roster(groups);
    bench.settle();
    bench.focus_and_enter(&format!("#{}", channel.name));
    bench.click("Mentions only");
    bench.settle();
    let command = GroupCommand::SetNotifications {
        group_id,
        channel_id: channel.id,
        mode: NotificationMode::Mentions,
    };
    assert_eq!(bench.groups().sent().last(), Some(&command));
}

#[cfg(windows)]
#[test]
fn quick_share_can_be_set_up_once_it_is_on() {
    let mut bench = app_settings("Quick Share");
    for control in ["Shortcut modifiers", "Shortcut key", "What to share"] {
        assert!(!bench.get(control).enabled, "{control}");
    }
    bench.focus_and_enter("Use Quick Share");
    assert_eq!(bench.focused(), "Use Quick Share");
    assert_eq!(bench.draft("What to share"), "Primary display");
    bench.click("Shortcut key");
    bench.settle();
    bench.click("K");
    bench.settle();
    bench.click("What to share");
    bench.settle();
    bench.click("Active window");
    bench.settle();
    let prefs = &bench.state().store.settings;
    assert_eq!((prefs.quick_key, &*prefs.quick_source), ('K', "window"));
    assert_eq!(bench.draft("What to share"), "Active window");
}

#[cfg(windows)]
#[test]
fn quick_share_says_how_to_stop_only_while_it_can_start() {
    let mut bench = app_settings("Quick Share");
    let stop =
        "To stop sharing, press Ctrl+Alt+Shift+F10 or use the tray icon. The room stays open.";
    assert!(!bench.has(stop));
    bench.focus_and_enter("Use Quick Share");
    assert!(bench.has(stop));
    bench.focus_and_enter("Use Quick Share");
    assert!(!bench.has(stop));
}

/// Nobody looks at the picker, which says it for every other share.
#[cfg(windows)]
#[test]
fn quick_share_says_that_sound_goes_along() {
    let mut bench = app_settings("Quick Share");
    let row = |bench: &Bench<Window>| {
        let row = |seen: &&Seen| seen.name == "What to share" && !seen.control;
        let row = bench.seen().find(row).expect("the row around it");
        row.description.clone().unwrap_or_default()
    };
    let sound = crate::presenter::AudioScope::from_setting(true).along();
    bench.state().store.settings.include_system_audio = true;
    bench.settle();
    assert_eq!(row(&bench), sound);
    bench.state().store.settings.quick_source = "window".into();
    bench.settle();
    assert!(row(&bench).starts_with("The one you are in") && row(&bench).ends_with(&*sound));
    bench.state().store.settings.include_system_audio = false;
    bench.settle();
    assert!(!row(&bench).contains("ound from"));
}

#[cfg(windows)]
#[test]
fn a_shortcut_that_shared_nothing_says_why_until_something_else_is_chosen() {
    let mut bench = app_settings("Quick Share");
    let prefs = &mut bench.state().store.settings;
    prefs.quick_share = true;
    prefs.quick_source = "a display that is somewhere else".into();
    bench.click_in(Part::Sidebar, "About");
    bench.click_in(Part::Sidebar, "Quick Share");
    let below = |bench: &Bench<Window>| {
        let row = |seen: &&Seen| seen.name == "What to share" && !seen.control;
        let row = bench.seen().find(row).expect("the row around it");
        row.description.clone().unwrap_or_default()
    };
    assert!(below(&bench).contains("isn't connected"));
    assert_eq!(bench.draft("What to share"), "Choose");
    bench.click("What to share");
    bench.settle();
    bench.click("Active window");
    bench.settle();
    let usual = below(&bench);
    bench.state().quick_error = Some(crate::quick_share::not_found("window").into());
    bench.settle();
    assert_ne!(below(&bench), usual);
    bench.click_in(Part::Sidebar, "About");
    bench.click_in(Part::Sidebar, "Quick Share");
    assert_eq!(below(&bench), usual, "that was then");
}

#[test]
fn a_format_keeps_the_keyboard_while_it_moves() {
    let mut bench = window(NORMAL);
    bench.scene("video-checked");
    let first = |bench: &mut Bench<Window>| bench.state().store.settings.codec_ranking.clone();
    assert!(!bench.get("Move AV1 up").enabled);
    bench.focus_and_enter("Move AV1 down");
    assert_eq!(first(&mut bench), ["vp9", "av1", "vp8"]);
    assert_eq!(bench.focused(), "Move AV1 down");
    bench.focus_and_enter("Move VP8 up");
    assert_eq!(first(&mut bench), ["vp9", "vp8", "av1"]);
    assert_eq!(bench.focused(), "Move VP8 up");
    // It is the first choice now and can't go higher. Enter once more must not
    // move another one.
    bench.key(Key::Enter);
    bench.settle();
    assert_eq!(first(&mut bench), ["vp8", "vp9", "av1"]);
    assert!(!bench.get("Move VP8 up").enabled);
    assert_eq!(bench.focused(), "Move VP8 down");
    bench.key(Key::Enter);
    bench.settle();
    assert_eq!(first(&mut bench), ["vp9", "vp8", "av1"]);
    assert_eq!(bench.focused(), "Move VP8 down");
}

/// The parts of the media engine must not change while something uses them.
#[test]
fn a_new_driver_is_looked_for_outside_of_rooms_and_calls() {
    let offered = |bench: &mut Bench<Window>| {
        bench.scene("video-checked");
        let reasons = [
            "Not during a room or a call.",
            "Not while you record or play something.",
        ];
        let said = |seen: &Seen| {
            seen.description
                .as_deref()
                .is_some_and(|it| reasons.contains(&it))
        };
        let offered = bench.get("Check again").enabled;
        assert_eq!(bench.seen().any(said), !offered);
        offered
    };
    let mut bench = window(NORMAL);
    assert!(offered(&mut bench));
    bench.scene("groups.call");
    assert!(!offered(&mut bench));
    let mut bench = window(NORMAL);
    bench.scene("groups.chat-voice-recording");
    assert!(!offered(&mut bench));
    let mut bench = window(NORMAL);
    bench.watch("live");
    assert!(!offered(&mut bench));
    // Its reason is still on screen, but the room has let go of everything.
    bench.watch("gone");
    assert!(offered(&mut bench));
    for (scene, over) in [("idle", false), ("ended", true)] {
        let ctx = bench.ctx.clone();
        bench.state.app.seed_demo_presenter(&ctx, scene);
        assert_eq!(offered(&mut bench), over, "{scene}");
    }
}

#[test]
fn another_look_for_formats_says_what_it_found_once() {
    let mut bench = window(NORMAL);
    bench.scene("video-checked");
    let words = [
        "Checking…",
        "Nothing new was found.",
        "The list above has changed.",
    ];
    let said = |bench: &Bench<Window>| {
        let spoken = bench.spoken();
        words.map(|words| spoken.contains(&words))
    };
    assert_eq!(said(&bench), [false; 3], "nobody asked");
    let look = |bench: &mut Bench<Window>, found: &[VideoCodecId]| {
        let (sender, answer) = std::sync::mpsc::channel();
        bench.state().codecs.look(answer);
        bench.settle();
        assert_eq!(said(bench), [true, false, false]);
        let codec = |codec| VideoCodecCapability {
            codec,
            hardware: false,
            available: true,
        };
        sender
            .send(found.iter().copied().map(codec).collect())
            .unwrap();
        bench.settle();
    };
    look(&mut bench, &[VideoCodecId::Vp8]);
    assert_eq!(said(&bench), [false, false, true]);
    look(&mut bench, &[VideoCodecId::Vp8]);
    assert_eq!(said(&bench), [false, true, false]);
    // It was read, so the page starts without it the next time.
    bench.click_in(Part::Sidebar, "About");
    bench.click_in(Part::Sidebar, "Video");
    assert_eq!(said(&bench), [false; 3]);
}

#[test]
fn checking_again_keeps_the_keyboard_and_forgets_what_a_room_lacked() {
    let mut bench = window(NORMAL);
    let scans = crate::settings::CodecScan::test_scans(&bench.ctx);
    for (scene, button, result) in [
        (
            "video-checked",
            "Check again",
            "The list above has changed.",
        ),
        ("video-failed", "Try again", "Nothing new was found."),
    ] {
        bench.scene(scene);
        let gap = Gap::Part(SharingGap::Runtime(String::new()));
        bench.state().room.check = ShareCheck::Unavailable(gap);
        bench.focus_and_enter(button);
        let reply = scans.try_recv().expect("Enter asked for a scan");
        assert_eq!(bench.state().room.check.gap(), None);
        assert!(bench.spoken().contains(&"Checking…"), "{button}");
        assert!(bench.get("Check again").busy, "{button}");
        assert_eq!(bench.focused(), "Check again", "{button}");

        reply.send(vec![]).unwrap();
        bench.settle();
        assert!(bench.spoken().contains(&result), "{button}");
        assert!(!bench.get("Check again").busy, "{button}");
        assert_eq!(bench.focused(), "Check again", "{button}");
    }
}

#[test]
fn what_this_computer_can_do_is_checked_again_after_a_failure() {
    let mut bench = window(NORMAL);
    let failed = |bench: &mut Bench<Window>| {
        bench.scene("video-failed");
        assert!(bench.has("Try again"));
        assert!(bench.get("Move AV1 down").enabled, "the order is known");
    };
    failed(&mut bench);
    bench.click("Try again");
    bench.settle();
    assert!(!bench.has("Try again"));
    failed(&mut bench);
    bench.click_in(Part::Sidebar, "About");
    bench.click_in(Part::Sidebar, "Video");
    assert!(!bench.has("Try again"), "nobody has to ask for it");
}
