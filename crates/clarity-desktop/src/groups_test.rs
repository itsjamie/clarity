//! What holds between the parts of [`Groups`]. Every part has tests of its
//! own beside it, and `app_test.rs` has those with the whole window.
use super::channel_chat::Access;
use super::demo::{Person, Profile, devices};
use super::devices::{LOOK, LinkSheet};
use super::private::Content;
use super::*;
use clarity_client::presence::{Previewed, Redeemed, group_creator_key};
use clarity_client::voice::VoiceEvent;
use clarity_protocol::{ChannelKind, DeviceLink, DirectState, GroupInvite, InvitationPreview};

const CREW: &str = "crew";

/// Signed in, with the groups of the demo.
struct Desk {
    groups: Groups,
    profile: Profile,
    ctx: egui::Context,
}

fn desk() -> Desk {
    let profile = Profile::new("groups");
    let groups = Groups::connected(&profile, demo::roster(&profile.code()));
    Desk {
        groups,
        profile,
        ctx: egui::Context::default(),
    }
}

impl Desk {
    /// One frame of the app.
    fn frame(&mut self, shown: Shown) {
        let with = Drive {
            store: &self.profile,
            runtime: None,
            shown,
            keys: true,
        };
        self.groups.drive(&self.ctx, with);
    }

    /// The user asks for this, and the server answers.
    fn ask(&mut self, command: GroupCommand, reply: Reply) {
        self.groups.issue(command);
        self.groups.deliver();
        self.groups.answer(reply);
    }

    fn list(&mut self, reply: Reply) {
        self.ask(GroupCommand::List, reply);
    }

    fn roster(&self) -> Vec<GroupSnapshot> {
        self.groups.roster().to_vec()
    }

    /// The sheet that links another device.
    fn sheet(&mut self) -> &mut LinkSheet {
        self.groups.private.link_sheet().expect("its page is open")
    }

    fn code_on_screen(&self) -> Option<&str> {
        match &self.groups.private.content {
            Content::Recovery { code, .. } => code.as_deref(),
            Content::Invitations { fresh, .. } => fresh.as_ref().map(|i| i.code.as_str()),
            _ => None,
        }
    }

    /// The invitation page, with a new link on it.
    fn invite(&mut self) {
        self.groups.invite(CREW);
        self.groups.deliver();
        let reply = invited(self.roster());
        self.groups.answer(Ok(reply));
        assert_eq!(self.code_on_screen(), Some("secret"));
    }
}

fn snapshot(groups: Vec<GroupSnapshot>) -> Reply {
    Ok(GroupReply::Snapshot { groups })
}

fn invited(mut groups: Vec<GroupSnapshot>) -> GroupReply {
    groups[0].invites.push(GroupInvite {
        id: "new".into(),
        expires_at: u64::MAX,
    });
    GroupReply::InviteCreated {
        groups,
        invite_id: "new".into(),
        token: "secret".into(),
    }
}

fn blocks() -> GroupReply {
    GroupReply::Blocks {
        codes: vec![],
        names: None,
    }
}

fn conversation(group: &str, channel: &str) -> Place {
    Place::Group {
        group: group.into(),
        pane: Pane::Conversation(channel.into()),
    }
}

const RECOVERY: Shown = Shown::Account(AccountSection::Recovery);

#[test]
fn an_open_conversation_outlives_every_answer_but_a_list_without_it() {
    for reply in [
        snapshot(desk().roster()),
        Ok(invited(desk().roster())),
        Ok(blocks()),
        Err(GroupError::Conflict),
        Err(GroupError::Forbidden),
        Err(GroupError::RateLimited),
        Err(GroupError::Unavailable),
    ] {
        let mut desk = desk();
        desk.groups.open_channel(CREW, "photos");
        desk.ask(GroupCommand::ListBlocks, reply);
        assert!(desk.groups.chats.showing(CREW, "photos"));
        assert_eq!(desk.groups.place(), Some(&conversation(CREW, "photos")));
        assert!(desk.groups.loaded());
        desk.list(snapshot(vec![]));
        assert!(!desk.groups.chats.showing(CREW, "photos"));
        assert_eq!(desk.groups.place(), None);
    }
}

#[test]
fn looking_again_reads_the_conversation_although_its_counts_are_the_same() {
    let mut desk = desk();
    desk.groups.open_channel(CREW, "photos");
    desk.groups.chats.answer(vec![]);
    desk.groups.chats.demo_draft("keep typing");
    // What the server pushes says nothing about this conversation.
    desk.groups.push_roster(desk.roster());
    assert!(!desk.groups.chats.wants_read());
    // Somebody may have edited a message, and no count shows that.
    desk.list(snapshot(desk.roster()));
    assert!(desk.groups.chats.wants_read());
    assert!(desk.groups.has_draft(CREW, "photos"));
}

#[test]
fn a_refused_list_ends_everything_even_when_a_lost_socket_hides_it() {
    // On a working connection, on the next one, and in the last answer of a
    // connection that closed right after it.
    for variant in 0..3 {
        let mut desk = desk();
        desk.groups.open_channel(CREW, "photos");
        desk.groups.call_demo(&desk.ctx);
        if variant == 1 {
            desk.groups.lose_connection(Instant::now());
            assert!(desk.groups.chats.showing(CREW, "photos"));
            desk.groups.reconnect();
        }
        if variant < 2 {
            desk.list(Err(GroupError::Forbidden));
        } else {
            desk.groups.refresh();
            desk.groups.deliver();
            let Some(Socket::Demo(log)) = desk.groups.link.socket() else {
                panic!("connected above")
            };
            let (_, tx) = log.pop().expect("sent above");
            tx.send(Err(GroupError::Forbidden)).expect("still waiting");
            // The worker ends with the connection, after its last answer.
            desk.groups.lose_connection(Instant::now());
        }
        assert_eq!(desk.groups.connection(), Connection::Refused);
        assert!(!desk.groups.loaded());
        assert!(desk.groups.roster().is_empty());
        assert_eq!(desk.groups.place(), None);
        assert!(!desk.groups.chats.showing(CREW, "photos"));
        assert!(desk.groups.call().is_none());
        // Only the user tries again.
        assert!(!desk.groups.link.wanted(false, Instant::now() + LONG));
        assert!(desk.groups.link.wanted(true, Instant::now()));
    }
}

/// Longer than any wait between two tries.
const LONG: std::time::Duration = std::time::Duration::from_secs(3600);

#[test]
fn a_lost_connection_keeps_what_was_confirmed_and_drops_codes_and_late_answers() {
    let mut desk = desk();
    desk.invite();
    let place = desk.groups.place().cloned();
    let leave = GroupCommand::Leave {
        group_id: "studio".into(),
    };
    desk.groups.issue(leave.clone());
    desk.groups.deliver();
    desk.groups.lose_connection(Instant::now());
    assert_eq!(desk.code_on_screen(), None);
    assert_eq!(desk.roster().len(), 6);
    assert_eq!(desk.groups.place(), place.as_ref());
    assert_eq!(desk.groups.connection(), Connection::Retrying);
    // The server may have done it, so only the user sends it again.
    let task = |desk: &Desk| desk.groups.task(|c| *c == leave);
    assert_eq!(task(&desk), Task::Failed(GroupError::Unavailable));
    desk.groups.reconnect();
    desk.groups.deliver();
    assert_eq!(desk.groups.sent(), [GroupCommand::List]);
    let roster = desk.roster();
    desk.groups.answer(snapshot(roster));
    assert_eq!(desk.groups.connection(), Connection::Ready);
    assert_eq!(task(&desk), Task::Failed(GroupError::Unavailable));
    desk.groups.retry();
    desk.groups.deliver();
    assert_eq!(desk.groups.sent(), [leave]);
}

#[test]
fn a_lost_connection_counts_after_a_moment_and_nobody_is_here_then() {
    let mut desk = desk();
    let before = desk.roster();
    let start = Instant::now();
    desk.groups.end_connection(Trouble::Unreachable, start);
    assert_eq!(
        desk.groups.follow_connection(start),
        Some(Live::MOMENT),
        "it is looked at again then"
    );
    assert_eq!(desk.groups.connection(), Connection::Ready);
    assert_eq!(desk.roster(), before);
    // Back in time, so nobody ever learns about it.
    desk.groups.reconnect();
    desk.groups.deliver();
    desk.groups.answer(snapshot(before.clone()));
    assert_eq!(desk.groups.follow_connection(start + Live::MOMENT), None);
    assert_eq!(desk.groups.connection(), Connection::Ready);
    assert_eq!(desk.roster(), before);

    desk.groups.lose_connection(start);
    assert_eq!(desk.groups.connection(), Connection::Retrying);
    // Everything else about the groups stays.
    let mut kept = before.clone();
    for member in kept.iter_mut().flat_map(|group| &mut group.members) {
        (member.online, member.voice_channel_id) = (false, None);
    }
    assert_ne!(kept, before);
    assert_eq!(desk.roster(), kept);
    desk.groups.reconnect();
    desk.groups.deliver();
    desk.groups.answer(snapshot(before.clone()));
    assert_eq!(desk.groups.connection(), Connection::Ready);
    assert_eq!(desk.roster(), before);
}

#[test]
fn an_answer_without_a_list_does_not_say_after_an_outage_that_everybody_is_offline() {
    // Such as "Try again" on the page of linked devices, or a command that waited.
    let devices = GroupReply::Devices {
        public_keys: vec![],
        names: Default::default(),
        link: None,
    };
    for reply in [Ok(devices), Err(GroupError::RateLimited)] {
        let mut desk = desk();
        let before = desk.roster();
        desk.groups.lose_connection(Instant::now());
        desk.groups.reconnect();
        desk.ask(GroupCommand::ListDevices, reply);
        desk.groups.follow_connection(Instant::now());
        assert_eq!(
            desk.groups.connection(),
            Connection::Retrying,
            "who is here is not known yet"
        );
        desk.groups.deliver();
        assert_eq!(desk.groups.sent(), [GroupCommand::List], "at once");
        desk.groups.answer(snapshot(before.clone()));
        assert_eq!(desk.groups.connection(), Connection::Ready);
        assert_eq!(desk.roster(), before);
    }
}

/// Nothing else would draw it then, because the next try can take long to fail.
#[test]
fn a_lost_connection_draws_the_window_again_when_it_starts_to_count() {
    let mut desk = desk();
    desk.groups
        .end_connection(Trouble::Unreachable, Instant::now());
    desk.groups.reconnect();
    let mut wakes = || {
        let ctx = desk.ctx.clone();
        crate::ui::testing::wakes(&ctx, || desk.frame(Shown::Elsewhere))
    };
    let left = wakes().expect("one more frame");
    assert!(left > Duration::ZERO && left <= Live::MOMENT, "{left:?}");
}

#[test]
fn a_first_list_that_fails_is_tried_again_and_at_once_when_the_server_is_back() {
    let mut desk = desk();
    desk.groups.use_account(None);
    desk.groups.reconnect();
    assert_eq!(desk.groups.connection(), Connection::Connecting);
    let now = Instant::now();
    desk.groups.lose_connection(now);
    assert_eq!(desk.groups.connection(), Connection::Retrying);
    assert!(!desk.groups.loaded());
    let due = desk.groups.link.wake().expect("it tries again by itself");
    assert!(due > now && due <= now + LONG);
    desk.groups.server_is_back();
    assert!(desk.groups.link.wanted(false, Instant::now()));
    desk.groups.reconnect();
    // Messages have a connection of their own.
    let messages = |desk: &mut Desk| {
        let link = &mut desk.groups.chats.link;
        link.connect(Socket::Demo(vec![]));
        link.closed(Trouble::Unreachable, now + LONG);
    };
    let waits = |desk: &Desk| !desk.groups.chats.link.wanted(false, Instant::now());
    messages(&mut desk);
    // Nobody knows yet whether it works.
    assert_eq!(desk.groups.connection(), Connection::Retrying);
    desk.groups.deliver();
    assert!(waits(&desk));
    desk.groups.answer(snapshot(vec![]));
    assert_eq!(desk.groups.connection(), Connection::Ready);
    assert!(desk.groups.loaded());
    assert!(!waits(&desk));
    // It alone was lost, so other answers say nothing about it.
    messages(&mut desk);
    desk.list(snapshot(vec![]));
    assert!(waits(&desk));
}

#[test]
fn a_server_without_groups_says_so_until_somebody_turns_them_on() {
    let mut desk = desk();
    desk.groups.use_account(None);
    desk.groups.reconnect();
    desk.groups.deliver();
    let now = Instant::now();
    desk.groups.end_connection(Trouble::NotEnabled, now);
    assert_eq!(desk.groups.connection(), Connection::NotEnabled);
    // It keeps looking, and asking again changes nothing by itself.
    assert!(desk.groups.link.wanted(false, now + LONG));
    desk.groups.reconnect();
    assert_eq!(desk.groups.connection(), Connection::NotEnabled);
    // The owner restarts the server with the key of this device.
    desk.groups.end_connection(Trouble::Unreachable, now);
    assert_eq!(desk.groups.connection(), Connection::Retrying);
    desk.groups.reconnect();
    desk.groups.deliver();
    desk.groups.answer(snapshot(vec![]));
    assert_eq!(desk.groups.connection(), Connection::Ready);
}

#[test]
fn a_code_survives_a_push_and_is_gone_once_its_page_is() {
    let issued = || {
        Ok(GroupReply::RecoveryIssued {
            token: "secret".into(),
        })
    };
    for left in [
        Shown::Elsewhere,
        Shown::Groups,
        Shown::Audio,
        Shown::Account(AccountSection::Devices),
    ] {
        let mut desk = desk();
        desk.frame(RECOVERY);
        desk.ask(GroupCommand::IssueRecovery, issued());
        let roster = desk.roster();
        desk.groups.push_roster(roster);
        desk.frame(RECOVERY);
        assert_eq!(desk.code_on_screen(), Some("secret"));
        desk.frame(left);
        desk.frame(RECOVERY);
        assert_eq!(desk.code_on_screen(), None);
        // One that comes too late is for nobody.
        desk.groups.issue(GroupCommand::IssueRecovery);
        desk.groups.deliver();
        desk.frame(left);
        desk.frame(RECOVERY);
        desk.groups.answer(issued());
        assert_eq!(desk.code_on_screen(), None);
    }
    let mut desk = desk();
    desk.invite();
    let roster = desk.roster();
    desk.groups.push_roster(roster);
    desk.frame(Shown::Groups);
    assert_eq!(desk.code_on_screen(), Some("secret"));
    // Someone used it or took it back.
    let mut roster = desk.roster();
    roster[0].invites.clear();
    desk.groups.push_roster(roster);
    assert_eq!(desk.code_on_screen(), None);
    desk.invite();
    let roster = desk.roster();
    desk.list(snapshot(roster));
    assert_eq!(desk.code_on_screen(), None, "after a refresh");
}

#[test]
fn a_new_invitation_is_copied_unless_its_page_closed() {
    let copied = |desk: &mut Desk| {
        let intents = desk.groups.take_intents();
        intents.into_iter().find_map(|intent| match intent {
            Intent::Copy(link) => Some(link.to_string()),
            _ => None,
        })
    };
    let mut desk = desk();
    let server = desk.profile.settings.signaling_server.clone();
    desk.invite();
    let link = format!("{server}/join#secret");
    assert_eq!(copied(&mut desk), Some(link));
    let roster = desk.roster();
    desk.groups.push_roster(roster);
    assert_eq!(copied(&mut desk), None, "once is enough");
    desk.groups.invite(CREW);
    desk.groups.deliver();
    desk.groups.open_channel(CREW, "photos");
    desk.frame(Shown::Groups);
    let reply = invited(desk.roster());
    desk.groups.answer(Ok(reply));
    assert_eq!(copied(&mut desk), None, "nobody expects it any more");
}

#[test]
fn a_friend_gets_the_code_where_the_server_can_open_no_links() {
    let mut desk = desk();
    desk.invite();
    let invitation = desk.groups.new_invitation().expect("the new one");
    assert_eq!(desk.groups.passed_on(&invitation), invitation.to_string());
    desk.groups.links = false;
    assert_eq!(desk.groups.passed_on(&invitation), "secret");
}

#[test]
fn personal_blocks_use_canonical_codes_and_reject_self() {
    let actor = "clr-ABCD-EFGH";
    assert_eq!(block_target(actor, "abcd efgh"), None);
    assert_eq!(block_target(actor, "bad"), None);
    assert_eq!(
        block_target(actor, "ijkl mnop").as_deref(),
        Some("clr-IJKL-MNOP")
    );
}

#[test]
fn another_account_starts_over() {
    let mut desk = desk();
    let own = desk.profile.code();
    desk.groups.open_channel(CREW, "photos");
    desk.groups.chats.demo_draft("not for the other account");
    desk.groups.call_demo(&desk.ctx);
    desk.frame(Shown::Account(AccountSection::Blocks));
    desk.groups.answer(Ok(blocks()));
    let Content::Blocks { entry, codes, .. } = &mut desk.groups.private.content else {
        panic!("its page is open")
    };
    assert!(codes.is_some());
    entry.push_str("clr-ABCD-EFGH");
    desk.groups.issue(GroupCommand::Block {
        code: "clr-ABCD-EFGH".into(),
    });
    desk.groups.deliver();
    let Some(Socket::Demo(log)) = desk.groups.link.socket() else {
        panic!("connected above")
    };
    let (_, answer) = log.pop().expect("sent above");

    desk.groups.use_account(Some([1; 32]));
    assert!(answer.is_closed(), "nobody waits for the old account");
    assert!(matches!(desk.groups.private.content, Content::Nothing));
    assert!(!desk.groups.busy());
    assert!(!desk.groups.loaded());
    assert_eq!(desk.groups.place(), None);
    assert!(desk.groups.call().is_none());
    assert!(!desk.groups.has_draft(CREW, "photos"));
    let code = clarity_protocol::code::encode(&[1; 32]);
    assert_eq!(*desk.groups.me, *code);
    // Moving around does not change the account.
    desk.frame(Shown::Elsewhere);
    assert_eq!(desk.groups.account, Account::Linked([1; 32]));
    desk.groups.use_account(None);
    assert_eq!(*desk.groups.me, *own);
}

#[test]
fn the_account_in_use_is_remembered_until_the_server_refuses_it() {
    let mut desk = desk();
    assert_eq!(
        desk.groups.linked_account(),
        None,
        "its own needs no memory"
    );
    desk.groups.use_account(Some([1; 32]));
    let linked = desk.groups.linked_account().expect("chosen just now");
    assert_eq!(linked.server, desk.profile.settings.signaling_server);
    assert_eq!(linked.account, group_creator_key([1; 32]));
    for trouble in [Trouble::Unreachable, Trouble::NotEnabled] {
        desk.groups.reconnect();
        desk.groups.deliver();
        desk.groups.end_connection(trouble, Instant::now());
        assert_eq!(desk.groups.linked_account().as_ref(), Some(&linked));
    }
    desk.groups.reconnect();
    desk.list(Err(GroupError::Forbidden));
    assert_eq!(desk.groups.linked_account(), None);
    // It stays in use here, so the user can look again. Asking alone brings
    // nothing back.
    assert_eq!(desk.groups.account, Account::Linked([1; 32]));
    desk.groups.reconnect();
    assert_eq!(desk.groups.connection(), Connection::Refused);
    assert_eq!(desk.groups.linked_account(), None);
    desk.list(snapshot(vec![]));
    assert_eq!(desk.groups.connection(), Connection::Ready);
    assert_eq!(desk.groups.linked_account(), Some(linked));
}

#[test]
fn a_remembered_account_counts_only_for_its_server_and_device() {
    let Desk { profile, ctx, .. } = desk();
    let device = profile.identity.as_ref().expect("signed in").public_key();
    let saved = LinkedAccount {
        server: profile.settings.signaling_server.clone(),
        device: group_creator_key(device),
        account: group_creator_key([1; 32]),
        recovered: false,
    };
    let changed = |change: fn(&mut LinkedAccount)| {
        let mut saved = saved.clone();
        change(&mut saved);
        saved
    };
    let mut own = saved.clone();
    own.account = own.device.clone();
    let recovered = Account::Recovered([1; 32]);
    for (linked, expected) in [
        (saved.clone(), Account::Linked([1; 32])),
        (changed(|a| a.recovered = true), recovered),
        (changed(|a| a.server.push('0')), Account::Own),
        (
            changed(|a| a.device = group_creator_key([2; 32])),
            Account::Own,
        ),
        (changed(|a| a.device.clear()), Account::Own),
        (
            changed(|a| a.account = "clr-ABCD-EFGH".into()),
            Account::Own,
        ),
        (own, Account::Own),
    ] {
        let mut store = Store::open_in(profile.dir()).expect("a profile");
        store.identity = profile.identity.clone();
        store.settings.linked_account = Some(linked);
        let mut groups = Groups::default();
        let with = Drive {
            store: &store,
            runtime: None,
            shown: Shown::Elsewhere,
            keys: true,
        };
        groups.drive(&ctx, with);
        assert_eq!(groups.account, expected);
        let me = clarity_protocol::code::encode(&expected.primary().unwrap_or(device));
        assert_eq!(*groups.me, *me);
    }
}

#[test]
fn the_list_of_devices_shows_that_this_one_looks_after_the_account() {
    // Whoever was cut off while recovering has entered the code of the account.
    let mut desk = desk();
    desk.groups.use_account(Some([1; 32]));
    let recovered = |desk: &Desk| desk.groups.linked_account().map(|linked| linked.recovered);
    assert_eq!(recovered(&desk), Some(false));
    for (answer, here) in [
        (Err(GroupError::Unavailable), false),
        (Ok(devices(&[], None)), true),
        (Err(GroupError::Forbidden), false),
    ] {
        desk.groups.reconnect();
        desk.ask(GroupCommand::ListDevices, answer);
        assert_eq!(recovered(&desk), Some(here));
    }
}

const DEVICES: Shown = Shown::Account(AccountSection::Devices);

/// What the server hands out for one more device.
fn device_code() -> Reply {
    Ok(GroupReply::DeviceLinkIssued {
        id: "code".into(),
        code: "K7QM4RTX9P".into(),
        seconds: 600,
    })
}

/// The page of linked devices with its sheet open, which asks for a code.
fn linking() -> Desk {
    let mut desk = desk();
    desk.frame(DEVICES);
    assert_eq!(desk.groups.sent(), [GroupCommand::ListDevices]);
    desk.groups.answer(Ok(devices(&[""], None)));
    desk.sheet().open();
    desk.frame(DEVICES);
    assert_eq!(desk.groups.sent(), [GroupCommand::IssueDeviceLink]);
    desk
}

#[test]
fn the_page_of_linked_devices_looks_for_the_new_one_while_it_can_come_in() {
    let mut desk = linking();
    let now = Instant::now();
    // Whether the app asks that much later.
    let looks = |desk: &mut Desk, times: u32| {
        let ctx = desk.ctx.clone();
        desk.groups.look_for_device(&ctx, now + times * LOOK);
        desk.groups.deliver();
        !desk.groups.sent().is_empty()
    };
    let code = |used_by| {
        let id = "code".into();
        Some(DeviceLink { id, used_by })
    };
    desk.groups.answer(device_code());
    assert!(!looks(&mut desk, 0), "not all the time");
    assert!(looks(&mut desk, 2));
    looks(&mut desk, 4);
    let sent = desk.groups.sent();
    assert_eq!(sent, [GroupCommand::ListDevices], "one at a time");
    // Nobody hears of a server that is busy. The next look is soon enough.
    desk.groups.answer(Err(GroupError::RateLimited));
    let listing = |desk: &Desk| desk.groups.task(|c| *c == GroupCommand::ListDevices);
    assert_eq!(listing(&desk), Task::Idle);
    assert!(desk.sheet().shows_a_code());
    // It goes on behind a closed sheet, because somebody may be typing.
    desk.sheet().close();
    assert!(looks(&mut desk, 6));
    desk.groups.answer(Ok(devices(&[""], code(None))));
    desk.sheet().open();
    assert!(looks(&mut desk, 8));
    let used = code(Some(demo::device_key(1)));
    desk.groups
        .answer(Ok(devices(&["", "Pixel 9, Chrome"], used)));
    assert!(!desk.sheet().shows_a_code());
    assert_eq!(desk.groups.private.devices().len(), 2);
    assert!(!looks(&mut desk, 10), "nobody else can come in");
}

#[test]
fn nobody_looks_for_a_device_where_nobody_could_see_it() {
    let now = Instant::now();
    let mut desk = linking();
    desk.groups.answer(device_code());
    let window = egui::ViewportInfo {
        minimized: Some(true),
        ..Default::default()
    };
    let hidden = egui::Context::default();
    let mut input = egui::RawInput::default();
    input.viewports.insert(input.viewport_id, window);
    hidden.run_ui(input, |_| {}).textures_delta.clear();
    desk.groups.look_for_device(&hidden, now + 2 * LOOK);
    assert!(!desk.groups.requests.asked());
    let ctx = desk.ctx.clone();
    desk.groups.lose_connection(now);
    desk.groups.look_for_device(&ctx, now + 2 * LOOK);
    assert!(!desk.groups.requests.asked(), "it has its own next try");
    // The code still works, so it is still there.
    assert!(desk.sheet().shows_a_code());
}

#[test]
fn a_code_that_the_server_refused_is_asked_for_once() {
    let mut desk = linking();
    desk.groups.answer(Err(GroupError::RateLimited));
    for _ in 0..3 {
        desk.frame(DEVICES);
    }
    assert!(!desk.sheet().asking() && !desk.sheet().shows_a_code());
    assert!(desk.groups.sent().is_empty());
    // The sheet says so. Nothing of it is left for the page.
    let issuing = desk.groups.task(|c| *c == GroupCommand::IssueDeviceLink);
    assert_eq!(issuing, Task::Idle);
}

/// What happens to the page, and how.
type Way = (&'static str, fn(&mut Desk));

#[test]
fn a_code_is_gone_with_its_page_and_with_the_access() {
    // Another page, and back.
    let mut desk = linking();
    desk.frame(RECOVERY);
    desk.frame(DEVICES);
    desk.groups.answer(device_code());
    assert!(!desk.sheet().shows_a_code(), "the first visit asked for it");
    let ways: [Way; 3] = [
        ("closed", |desk| {
            desk.frame(Shown::Elsewhere);
            desk.frame(DEVICES);
        }),
        ("refused", |desk| desk.list(Err(GroupError::Forbidden))),
        ("no longer its own", |desk| {
            desk.ask(GroupCommand::ListDevices, Err(GroupError::Forbidden));
        }),
    ];
    for (way, go) in ways {
        let mut desk = linking();
        desk.groups.answer(device_code());
        assert!(desk.sheet().shows_a_code());
        go(&mut desk);
        assert!(!desk.sheet().shows_a_code(), "{way}");
        desk.sheet().open();
        assert!(desk.sheet().asking(), "{way}: nothing is left of it");
    }
}

#[test]
fn a_device_that_the_other_one_lets_in_uses_its_account_and_its_name() {
    let mut desk = desk();
    desk.groups.call_demo(&desk.ctx);
    let linked = |name: Option<&str>| Redeemed::Linked {
        account: [2; 32],
        name: name.map(str::to_owned),
    };
    let taken = |desk: &mut Desk| {
        let intents = desk.groups.take_intents();
        intents.into_iter().find_map(|intent| match intent {
            Intent::TakeName(name) => Some(name),
            _ => None,
        })
    };
    desk.groups.offer_device_code("K7QM4RTX9P".into());
    desk.frame(Shown::Elsewhere);
    assert_eq!(
        desk.groups.account,
        Account::Own,
        "a link alone does nothing"
    );
    desk.groups.answer_device_code(linked(Some("Sam")));
    desk.frame(Shown::Elsewhere);
    assert_eq!(desk.groups.account, Account::Linked([2; 32]));
    assert!(desk.groups.call().is_none() && !desk.groups.loaded());
    assert_eq!(taken(&mut desk).as_deref(), Some("Sam"));
    // The one before never had a name.
    desk.groups.use_account(None);
    desk.groups.offer_device_code("K7QM4RTX9P".into());
    desk.groups.answer_device_code(linked(None));
    desk.frame(Shown::Elsewhere);
    assert_eq!(desk.groups.account, Account::Linked([2; 32]));
    assert_eq!(taken(&mut desk), None);
}

#[test]
fn recovery_selects_the_original_account_but_not_an_invalid_one() {
    let mut desk = desk();
    let recover = || GroupCommand::Recover {
        token: "typed".into(),
    };
    let recovered = |public_key| Ok(GroupReply::Recovered { public_key });
    desk.frame(RECOVERY);
    desk.ask(recover(), recovered("invalid".into()));
    let task = desk.groups.task(|c| *c == recover());
    assert_eq!(task, Task::Failed(GroupError::Invalid));
    assert_eq!(desk.groups.account, Account::Own);
    assert!(desk.groups.loaded(), "nothing else changed");
    desk.ask(recover(), recovered(group_creator_key([2; 32])));
    assert_eq!(desk.groups.account, Account::Recovered([2; 32]));
    assert!(matches!(desk.groups.private.content, Content::Nothing));
    assert!(!desk.groups.loaded());
    // To the button for its next code.
    assert_eq!(desk.groups.forms.focus, Focus::Back(Field::Recovery));
}

fn redeem() -> GroupCommand {
    GroupCommand::Redeem {
        token: "invite".into(),
    }
}

/// With this invitation open, and what the server says about it.
fn invited_by(found: Previewed) -> Desk {
    let mut desk = desk();
    desk.groups.open_invitation("invite".into());
    desk.groups.answer_invitation(found);
    desk.frame(Shown::Groups);
    desk
}

/// The groups there are and one more.
fn with_new(desk: &Desk, id: &str) -> Vec<GroupSnapshot> {
    let mut groups = desk.roster();
    groups.push(GroupSnapshot {
        id: id.into(),
        ..groups[0].clone()
    });
    groups
}

fn offer(id: &str) -> Previewed {
    Previewed::Offered(InvitationPreview {
        id: id.into(),
        group: "Film club".into(),
        members: 5,
        full: false,
        from: Some("Mara".into()),
    })
}

#[test]
fn an_invitation_stays_open_until_it_led_somewhere_and_goes_with_its_page() {
    let mut desk = invited_by(Previewed::Untold);
    for error in [GroupError::RateLimited, GroupError::Unavailable] {
        desk.ask(redeem(), Err(error));
        // The list has nothing new, so nobody got in.
        desk.frame(Shown::Groups);
        let groups = desk.roster();
        desk.groups.answer(snapshot(groups));
        assert!(desk.groups.invitation.is_some());
        let task = desk.groups.task(|c| *c == redeem());
        assert_eq!(task, Task::Failed(error), "it says so on that page");
    }
    // Home and the settings leave it alone, as every other place.
    desk.frame(Shown::Elsewhere);
    assert_eq!(desk.groups.place(), Some(&Place::Invitation));
    assert!(desk.groups.invitation.is_some());
    // The question about another one starts over.
    desk.groups.open_invitation("other".into());
    assert_eq!(desk.groups.task(|c| *c == redeem()), Task::Idle);
    desk.groups.open_add();
    desk.frame(Shown::Groups);
    assert!(desk.groups.invitation.is_none());
}

#[test]
fn where_an_invitation_led_is_remembered_without_its_code() {
    let mut desk = invited_by(offer("new"));
    desk.groups.join();
    desk.groups.deliver();
    let groups = with_new(&desk, "new");
    desk.groups.answer(snapshot(groups));
    assert_eq!(desk.groups.open_group_id(), Some("new"));
    let [Intent::UsedInvitation(used)] = &desk.groups.take_intents()[..] else {
        panic!("it is remembered");
    };
    assert_eq!(used.group, "new");
    assert!(!format!("{used:?}").contains("invite\""));
    assert_ne!(used.digest, "invite");
}

#[test]
fn a_list_settles_whether_a_join_with_a_lost_answer_worked() {
    let mut desk = invited_by(offer("new"));
    // The first list has not arrived. Only one from before says what is new.
    desk.groups.roster = None;
    desk.groups.join();
    desk.groups.deliver();
    assert_eq!(desk.groups.sent(), [GroupCommand::List]);
    let roster = demo::roster(&desk.profile.code());
    desk.groups.answer(snapshot(roster));
    desk.groups.deliver();
    assert_eq!(desk.groups.sent(), [redeem()]);
    desk.groups.answer(Err(GroupError::Unavailable));
    assert_eq!(desk.groups.place(), Some(&Place::Invitation));
    // Another group came at the same time, such as one made on another device.
    let groups = with_new(&desk, "another");
    desk.groups.push_roster(groups);
    assert_eq!(desk.groups.place(), Some(&Place::Invitation));
    let groups = with_new(&desk, "new");
    desk.groups.push_roster(groups);
    assert_eq!(desk.groups.open_group_id(), Some("new"));
    desk.groups.deliver();
    let sent = desk.groups.sent();
    assert!(matches!(&sent[..], [GroupCommand::SetPresence { group_id, .. }] if group_id == "new"));
}

#[test]
fn joining_or_creating_a_group_shows_you_to_its_members_unless_you_said_no() {
    let show = |group: &str| GroupCommand::SetPresence {
        group_id: group.into(),
        visible: true,
        include_voice: Some(true),
    };
    let create = GroupCommand::Create {
        name: "Friends".into(),
    };
    for command in [redeem(), create] {
        for hidden in [false, true] {
            for left in [false, true] {
                let mut desk = invited_by(Previewed::Untold);
                let mut groups = desk.roster();
                groups[0].id = "new".into();
                groups.extend(desk.roster());
                if command != redeem() {
                    desk.groups.open_add();
                }
                desk.groups.forms.hidden = hidden;
                desk.groups.issue(command.clone());
                desk.groups.deliver();
                if left {
                    // The answer finds the user somewhere else.
                    desk.groups.open_channel(CREW, "photos");
                }
                desk.groups.answer(snapshot(groups.clone()));
                let here = desk.groups.place().cloned();
                assert_eq!(here == Some(conversation(CREW, "photos")), left);
                desk.groups.deliver();
                let sent = if hidden { vec![] } else { vec![show("new")] };
                assert_eq!(desk.groups.sent(), sent);
                if !hidden {
                    desk.groups.answer(snapshot(groups));
                    desk.groups.deliver();
                    assert!(desk.groups.sent().is_empty(), "only once");
                }
            }
        }
    }
}

#[test]
fn a_typed_name_clears_only_for_the_command_that_used_it() {
    let mut forms = Forms {
        group: " Friends ".into(),
        ..Default::default()
    };
    let create = |name: &str| GroupCommand::Create { name: name.into() };
    forms.used(&GroupCommand::List);
    forms.used(&create("Older"));
    assert_eq!(forms.group, " Friends ");
    forms.used(&create("Friends"));
    assert_eq!(forms.group, "");
    let (group_id, name) = (|| "g".to_owned(), || "study".to_owned());
    for (field, command) in [
        (
            Field::Group,
            GroupCommand::Rename {
                group_id: group_id(),
                name: name(),
            },
        ),
        (
            Field::NewChannel { voice: false },
            GroupCommand::CreateChannel {
                group_id: group_id(),
                name: name(),
                kind: ChannelKind::Text,
            },
        ),
        (
            Field::NewChannel { voice: true },
            GroupCommand::CreateChannel {
                group_id: group_id(),
                name: name(),
                kind: ChannelKind::Voice,
            },
        ),
        (
            Field::Channel("c".into()),
            GroupCommand::RenameChannel {
                group_id: group_id(),
                channel_id: "c".into(),
                name: name(),
            },
        ),
    ] {
        let other = ("other".to_owned(), field.clone());
        let key = (group_id(), field);
        forms.names.insert(other.clone(), name());
        forms.names.insert(key.clone(), "typed since".into());
        forms.used(&command);
        assert!(forms.names.contains_key(&key), "that is a new entry");
        forms.names.insert(key.clone(), " study ".into());
        forms.used(&command);
        assert!(!forms.names.contains_key(&key));
        assert!(forms.names.remove(&other).is_some());
    }
}

/// The settings of one group with these names being changed.
fn renaming(fields: &[&Field]) -> Forms {
    let open = |field: &&Field| ((CREW.to_owned(), (*field).clone()), "new".to_owned());
    Forms {
        names: fields.iter().map(open).collect(),
        ..Default::default()
    }
}

#[test]
fn the_keyboard_goes_into_a_name_that_opens_and_back_when_it_closes() {
    let field = Field::Channel("photos".into());
    let other = Field::Channel("general".into());
    let key = (CREW.to_owned(), field.clone());
    let mut forms = renaming(&[&field]);
    forms.focus = Focus::Into(field.clone());
    assert!(!forms.opened(&other) && !forms.returned(&field));
    assert!(forms.opened(&field));
    assert!(!forms.opened(&field), "only once");
    // The keyboard is in it, or on a button beside it.
    forms.drawn(&field, true);
    forms.drawn(&other, false);
    forms.close(&key);
    assert!(forms.names.is_empty());
    assert!(!forms.returned(&other));
    assert!(forms.returned(&field));
    assert!(!forms.returned(&field), "only once");
    // Whoever is somewhere else by now stays there.
    let mut forms = renaming(&[&field]);
    forms.drawn(&field, true);
    forms.drawn(&field, false);
    forms.close(&key);
    assert_eq!(forms.focus, Focus::Stay);
    for focus in [Focus::Into(field.clone()), Focus::Back(field.clone())] {
        let mut forms = renaming(&[&field]);
        forms.drawn(&field, true);
        forms.focus = focus;
        forms.arrived();
        assert_eq!(forms.focus, Focus::Stay);
        forms.close(&key);
        assert_eq!(forms.focus, Focus::Stay, "it closed on another page");
    }
}

#[test]
fn escape_closes_the_name_that_the_keyboard_is_in_first() {
    let [general, photos] = ["general", "photos"].map(|id| Field::Channel(id.into()));
    let typed = Field::NewChannel { voice: false };
    let left = |forms: &Forms| -> Vec<_> {
        let names = forms.names.keys();
        names.map(|(_, field)| field.clone()).collect()
    };
    let mut forms = renaming(&[&Field::Group, &general, &photos, &typed]);
    assert!(!forms.escape("studio", Section::Channels));
    assert!(!forms.escape(CREW, Section::Members));
    forms.drawn(&photos, true);
    assert!(forms.escape(CREW, Section::Channels));
    assert_eq!(left(&forms), [Field::Group, typed.clone(), general.clone()]);
    assert_eq!(forms.focus, Focus::Back(photos));
    assert!(forms.escape(CREW, Section::Channels));
    // What was typed for a new channel is a draft, and nothing opened it.
    assert_eq!(left(&forms), [Field::Group, typed.clone()]);
    assert!(!forms.escape(CREW, Section::Channels));
    assert!(forms.escape(CREW, Section::Overview));
    assert_eq!(left(&forms), [typed]);
}

#[test]
fn a_place_chosen_before_the_first_list_waits_for_access() {
    let open = |choose: fn(&mut Groups)| {
        let mut desk = desk();
        let roster = desk.roster();
        desk.groups.use_account(None);
        desk.groups.reconnect();
        choose(&mut desk.groups);
        // Such as from an alert, right after the start.
        assert!(!desk.groups.chats.showing(CREW, "photos"));
        assert!(desk.groups.place().is_some());
        desk.groups.deliver();
        desk.groups.answer(snapshot(roster));
        desk
    };
    let known = open(|groups| groups.open_channel(CREW, "photos"));
    assert_eq!(known.groups.place(), Some(&conversation(CREW, "photos")));
    assert!(known.groups.chats.showing(CREW, "photos"));
    assert_eq!(known.groups.places.notice(), None);
    let group = open(|groups| groups.open_group("studio"));
    assert!(group.groups.chats.showing("studio", "announcements"));
    let archive = open(|groups| groups.open_direct("dm-jules"));
    assert!(archive.groups.chats.showing("dm-jules", "messages"));
    // A voice channel holds no messages, and nobody has heard of the other.
    for gone in [
        open(|groups| groups.open_channel(CREW, "lounge")),
        open(|groups| groups.open_channel(CREW, "gone")),
    ] {
        assert!(!gone.groups.chats.showing(CREW, "lounge"));
        assert!(gone.groups.chats.showing(CREW, "general"));
        assert!(gone.groups.places.notice().is_some(), "it says why");
    }
    let unknown = open(|groups| groups.open_group("unknown"));
    assert_eq!(unknown.groups.place(), None);
    assert!(unknown.groups.places.notice().is_some());
}

#[test]
fn a_direct_message_is_for_writing_only_while_both_agree() {
    let change = |desk: &mut Desk, change: fn(&mut GroupSnapshot)| {
        let mut roster = desk.roster();
        let dm = roster.iter_mut().find(|g| g.id == "dm-mara");
        change(dm.expect("in the demo"));
        desk.groups.push_roster(roster);
    };
    let access = |desk: &Desk| desk.groups.chats.access("dm-mara", "messages");
    let mut desk = desk();
    desk.groups.open_direct("dm-mara");
    assert_eq!(access(&desk), Some(Access::Writable));
    // It ends while it is open. What was said is there for whoever asks.
    change(&mut desk, |dm| {
        dm.direct.as_mut().expect("a direct message").state = DirectState::Archived;
    });
    assert_eq!(access(&desk), None);
    desk.groups.open_direct("dm-mara");
    assert_eq!(access(&desk), Some(Access::Archive));
    // Both agreed again.
    change(&mut desk, |dm| {
        dm.direct.as_mut().expect("a direct message").state = DirectState::Active;
    });
    assert_eq!(access(&desk), Some(Access::Writable));
    // Nothing from somebody blocked stays, and an old link to it is no way in.
    change(&mut desk, |dm| {
        dm.members.push(clarity_protocol::GroupMember {
            code: Person::Mara.code(),
            name: None,
            role: clarity_protocol::GroupRole::Member,
            online: false,
            blocked: true,
            voice_channel_id: None,
        });
    });
    assert_eq!(access(&desk), None);
    assert_eq!(desk.groups.place(), None);
    desk.groups.open_direct("dm-mara");
    assert_eq!(access(&desk), None);
    assert!(
        !desk
            .groups
            .directs()
            .iter()
            .any(|row| row.group == "dm-mara")
    );
    // A request has no messages yet.
    desk.groups.open_direct("dm-ren");
    assert!(desk.groups.place().is_some());
    assert!(!desk.groups.chats.showing("dm-ren", "messages"));
}

#[test]
fn only_committed_voice_sliders_follow_a_friend_between_calls_and_restarts() {
    use crate::volume::Volume;
    use clarity_client::voice::{RemoteMic, RemoteScreen, VoicePeer};
    let mut desk = desk();
    desk.groups.call_demo(&desk.ctx);
    let volume = |groups: &Groups, id: &str| {
        groups
            .call()
            .unwrap()
            .people
            .into_iter()
            .find(|p| p.id == id)
            .unwrap()
            .volume
    };
    let slider = |id: &str, percent, dragging| CallAct::Volume {
        id: id.into(),
        percent,
        dragging,
    };
    let roster = |id: &str, code| {
        VoiceEvent::Roster(vec![VoicePeer {
            sid: id.into(),
            code,
            microphone: RemoteMic::Open,
            screen: RemoteScreen::None,
        }])
    };
    assert_eq!(volume(&desk.groups, "Dan"), Volume::Playing(100));
    desk.groups.call_act(slider("Dan", 145, true));
    desk.groups.call_act(slider("stale", 50, false));
    assert!(!desk.groups.remember_preferences(&mut desk.profile.settings));
    desk.groups.call_act(slider("Dan", 145, false));
    desk.groups.call_act(CallAct::MutePerson("Dan".into()));
    desk.groups.call_act(slider("Dan", 0, false));
    assert_eq!(volume(&desk.groups, "Dan"), Volume::Muted(145));
    assert!(desk.groups.remember_preferences(&mut desk.profile.settings));
    desk.profile.persist_settings().unwrap();

    desk.groups.call_says(
        &desk.ctx,
        vec![
            VoiceEvent::Roster(Vec::new()),
            roster("new", Person::Dan.code()),
        ],
    );
    assert_eq!(volume(&desk.groups, "new"), Volume::Playing(145));
    desk.groups
        .call_says(&desk.ctx, vec![roster("new", Person::Mara.code())]);
    assert_eq!(volume(&desk.groups, "new"), Volume::Playing(100));

    let mut profile = Store::open_in(desk.profile.dir()).unwrap();
    profile.identity.clone_from(&desk.profile.identity);
    let mut later = Groups::connected(&profile, desk.roster());
    later.call_demo(&desk.ctx);
    assert_eq!(volume(&later, "Dan"), Volume::Playing(145));
    assert_eq!(volume(&later, "Mara"), Volume::Playing(100));
    later.use_account(Some([9; 32]));
    later.bind(&profile);
    later.push_roster(desk.roster());
    later.call_demo(&desk.ctx);
    assert_eq!(volume(&later, "Dan"), Volume::Playing(100));
    desk.groups
        .call_says(&desk.ctx, vec![roster("joined", Person::Dan.code())]);
    desk.groups.call_act(slider("joined", 100, false));
    assert!(desk.groups.remember_preferences(&mut desk.profile.settings));
    assert!(
        desk.profile.settings.group_preferences[&desk.profile.code()]
            .volumes
            .is_empty()
    );
}

#[test]
fn channel_choices_survive_a_restart_without_joining_or_crossing_accounts_or_servers() {
    let mut desk = desk();
    desk.groups.open_channel("studio", "design-review");
    desk.groups.open_channel(CREW, "photos");
    desk.groups.call_demo(&desk.ctx);
    assert!(desk.groups.open_call());
    desk.groups.open_group("studio");
    assert_eq!(
        desk.groups.place(),
        Some(&conversation("studio", "design-review"))
    );
    desk.groups.open_group(CREW);
    let lounge = Place::Group {
        group: CREW.into(),
        pane: Pane::Voice("lounge".into()),
    };
    assert_eq!(desk.groups.place(), Some(&lounge));
    assert!(desk.groups.chats.showing(CREW, "photos"));
    desk.groups.call_act(CallAct::Leave);
    desk.frame(Shown::Groups);
    assert_eq!(desk.groups.place(), Some(&conversation(CREW, "photos")));
    desk.groups.open_direct("dm-mara");
    assert!(desk.groups.remember_preferences(&mut desk.profile.settings));
    assert!(!desk.groups.remember_preferences(&mut desk.profile.settings));
    desk.profile.persist_settings().unwrap();
    let mut profile = Store::open_in(desk.profile.dir()).unwrap();
    profile.identity.clone_from(&desk.profile.identity);
    let mut later = Groups::connected(&profile, desk.roster());
    assert!(later.place().is_none());
    assert!(later.recent().is_empty());
    later.open_group("studio");
    assert_eq!(
        later.place(),
        Some(&conversation("studio", "design-review"))
    );
    later.open_group(CREW);
    assert_eq!(later.place(), Some(&lounge));
    assert!(later.call().is_none());
    assert!(later.take_intents().is_empty());
    later.use_account(Some([9; 32]));
    later.bind(&profile);
    later.push_roster(desk.roster());
    later.open_group(CREW);
    assert_eq!(later.place(), Some(&conversation(CREW, "general")));
    profile.settings.signaling_server = "https://other.example".into();
    let mut other = Groups::connected(&profile, desk.roster());
    other.open_group(CREW);
    assert_eq!(other.place(), Some(&conversation(CREW, "general")));
}

#[test]
fn the_page_of_a_call_closes_with_the_call() {
    let call = Place::Group {
        group: CREW.into(),
        pane: Pane::Voice("lounge".into()),
    };
    for on_screen in [Shown::Groups, Shown::Elsewhere] {
        let mut desk = desk();
        desk.groups.open_channel(CREW, "photos");
        desk.groups.call_demo(&desk.ctx);
        desk.groups.open_call();
        assert_eq!(desk.groups.place(), Some(&call));
        // The text beside the call is the group's own.
        assert!(desk.groups.chats.showing(CREW, "photos"));
        desk.groups.call_act(CallAct::Leave);
        desk.frame(on_screen);
        assert_eq!(desk.groups.place(), Some(&conversation(CREW, "photos")));
        assert_eq!(desk.groups.call_end(), None);
        assert!(!desk.groups.open_call());
    }
}

#[test]
fn a_call_that_ended_by_itself_stays_until_it_is_closed_or_joined_again() {
    let mut desk = desk();
    desk.groups.call_demo(&desk.ctx);
    let ended = |desk: &mut Desk| {
        let events = vec![VoiceEvent::Ended(VoiceEnd::Lost)];
        desk.groups.call_says(&desk.ctx, events);
    };
    ended(&mut desk);
    assert!(desk.groups.call().is_none());
    let lounge = Some((CREW.to_owned(), "lounge".to_owned()));
    let end = desk.groups.call_end().expect("nobody left it");
    assert_eq!(end.reason, EndReason::Call(VoiceEnd::Lost));
    assert_eq!(end.again, lounge);
    // Its page says how it ended, on whatever screen the user was.
    assert!(desk.groups.open_call());
    desk.frame(Shown::Groups);
    let pane = |desk: &Desk| match desk.groups.place() {
        Some(Place::Group { pane, .. }) => pane.clone(),
        _ => panic!("in a group"),
    };
    assert_eq!(pane(&desk), Pane::Voice("lounge".into()));
    let mut silent = desk.roster();
    silent[0].voice_enabled = Some(false);
    desk.groups.push_roster(silent);
    let end = desk.groups.call_end().expect("still there");
    assert_eq!(end.again, None, "there is nothing to join any more");
    desk.groups.call_act(CallAct::Leave);
    desk.frame(Shown::Groups);
    assert_eq!(desk.groups.call_end(), None);
    assert_eq!(pane(&desk), Pane::Conversation("general".into()));
}

#[test]
fn whoever_gives_up_the_place_of_a_call_leaves_the_call_and_sees_no_failure() {
    let (group, other) = (|| CREW.to_owned(), || "book-club".to_owned());
    let delete = |channel: &str| GroupCommand::DeleteChannel {
        group_id: group(),
        channel_id: channel.into(),
    };
    for (command, ends) in [
        (GroupCommand::Leave { group_id: group() }, true),
        (GroupCommand::Delete { group_id: group() }, true),
        (delete("lounge"), true),
        (delete("photos"), false),
        (GroupCommand::Leave { group_id: other() }, false),
        (GroupCommand::List, false),
    ] {
        let mut desk = desk();
        desk.groups.call_demo(&desk.ctx);
        let without = |id: &str| {
            let mut groups = desk.roster();
            groups.retain(|g| g.id != id);
            groups
        };
        let left = match &command {
            GroupCommand::Leave { group_id } | GroupCommand::Delete { group_id } => {
                without(group_id)
            }
            _ => desk.roster(),
        };
        desk.ask(command.clone(), snapshot(left));
        assert_eq!(desk.groups.call().is_none(), ends, "{command:?}");
        assert_eq!(desk.groups.call_end(), None, "{command:?}");
    }
}

#[test]
fn whoever_shares_in_a_channel_that_goes_away_is_told_wherever_they_look() {
    let mut desk = desk();
    let scene = |desk: &mut Desk, name| {
        let shown = desk.groups.demo_scene(&desk.ctx, &desk.profile, name);
        assert!(shown, "{name}");
    };
    let told = |desk: &mut Desk| {
        let mut groups = desk.roster();
        groups[0].voice_enabled = Some(false);
        desk.groups.push_roster(groups);
        desk.groups.take_intents()
    };
    scene(&mut desk, "call");
    assert_eq!(told(&mut desk), [], "nothing was shared");
    scene(&mut desk, "call-sharing");
    let over = Intent::ShareOver(Notice::ShareEnded);
    assert_eq!(told(&mut desk), [over]);
}

#[test]
fn a_call_that_never_started_says_why_and_offers_to_try_again() {
    use VoiceEnd::*;
    let mut desk = desk();
    let mut titles = vec![];
    for end in [
        Full,
        OtherDevice,
        TooManyTries,
        Unavailable,
        ForwardingRequired,
        Refused,
        NotConnected,
    ] {
        desk.groups.call_demo(&desk.ctx);
        desk.groups
            .call_says(&desk.ctx, vec![VoiceEvent::Ended(end)]);
        let reason = desk.groups.call_end().expect("nobody left it").reason;
        assert_eq!(reason, EndReason::Call(end));
        assert_eq!(reason.retry(), "Try again");
        assert_eq!(reason.brief(), "Couldn't join");
        titles.push(reason.explain().0);
    }
    for end in [Lost, Removed].map(EndReason::Call) {
        assert_eq!(end.retry(), "Join again");
        assert_eq!(end.brief(), "The call ended");
        titles.push(end.explain().0);
    }
    let all = titles.len();
    titles.sort_unstable();
    titles.dedup();
    assert_eq!(titles.len(), all, "each reason has words of its own");
}

/// Tasks that are given to it never run, so nothing connects anywhere.
fn idle_runtime() -> tokio::runtime::Runtime {
    let mut runtime = tokio::runtime::Builder::new_current_thread();
    runtime.build().expect("a runtime")
}

#[test]
fn a_call_takes_the_microphone_from_its_test() {
    let runtime = idle_runtime();
    let mut desk = desk();
    desk.groups.setup.test_demo();
    let to = ("crew", "lounge");
    assert!(desk.groups.can_join_call(to.0, to.1));
    desk.groups
        .join_call(&desk.ctx, &desk.profile, Some(runtime.handle()), to);
    assert!(desk.groups.call().is_some());
    assert!(!desk.groups.setup.listens());
}

#[test]
fn devices_are_listed_while_the_settings_show_them() {
    use std::time::{Duration, Instant};
    let start = (desk(), idle_runtime(), Shown::Elsewhere);
    let mut bench = crate::ui::testing::Bench::new(start, |ui, (desk, runtime, shown)| {
        let with = Drive {
            store: &desk.profile,
            runtime: Some(runtime.handle()),
            shown: *shown,
            keys: true,
        };
        desk.groups.drive(ui.ctx(), with);
        if *shown == Shown::Audio {
            let audio = &mut desk.profile.settings.audio;
            let _ = desk.groups.audio_settings(ui, &Palette::clarity(), audio);
        }
    });
    for _ in 0..3 {
        std::thread::sleep(Duration::from_millis(20));
        bench.step(vec![]);
        assert!(!bench.state.0.groups.setup.has_looked());
    }
    bench.state.2 = Shown::Audio;
    let start = Instant::now();
    while !bench.state.0.groups.setup.has_looked() {
        assert!(start.elapsed() < Duration::from_secs(10), "nobody looks");
        std::thread::sleep(Duration::from_millis(5));
        bench.step(vec![]);
    }
    bench.click("Speakers");
    assert!(bench.has("Headset"));
}

#[test]
fn leaving_the_audio_settings_ends_the_microphone_test() {
    let mut desk = desk();
    desk.groups.setup.test_demo();
    desk.frame(Shown::Audio);
    assert!(desk.groups.setup.listens());
    desk.frame(Shown::Elsewhere);
    assert!(!desk.groups.setup.listens());
}
