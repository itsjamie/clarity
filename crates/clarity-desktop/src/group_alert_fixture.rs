//! Two real desktop subscribers, one sender and a disposable loopback server.
use super::*;
use crate::ui::testing::Bench;
use clarity_client::presence::{group_command, group_creator_key};
use clarity_identity::{GroupAlerts, Identity};
use clarity_protocol::ChannelKind;
use std::{
    process::{Child, Command},
    time::Duration,
};

pub(crate) fn run_in_disposable_profile() -> bool {
    const CHILD: &str = "CLARITY_LINKED_PROFILE_TEST";
    if std::env::var_os(CHILD).is_none() {
        let dir = std::env::temp_dir().join(format!("clarity-groups-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&dir).unwrap();
        let result = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--ignored",
                "--exact",
                std::thread::current().name().unwrap(),
            ])
            .env(CHILD, &dir)
            .env("CLARITY_CONFIG_DIR", &dir)
            .status();
        std::fs::remove_dir_all(dir).unwrap();
        assert!(result.unwrap().success());
        return true;
    }
    assert_eq!(
        std::env::var_os(CHILD),
        std::env::var_os("CLARITY_CONFIG_DIR")
    );
    false
}

struct Server(Child);
impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

enum Step {
    Minimize,
    Subscribe,
    FirstPost,
    Handoff,
    SecondPost,
    Done,
}

pub(crate) struct Fixture {
    _server: Server,
    pub(super) runtime: tokio::runtime::Runtime,
    pub(super) readers: [(Groups, Store); 2],
    pub(super) sender: PresenceConfig,
    pub(super) group_id: String,
    pub(super) channel_id: String,
    step: Step,
}

impl Fixture {
    pub(crate) fn new() -> Self {
        let dir = std::path::PathBuf::from(std::env::var_os("CLARITY_CONFIG_DIR").unwrap());
        let addr = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap();
        let base = format!("http://{addr}");
        let profile = |name| {
            let mut store = Store::open().unwrap();
            store.identity = Some(Identity::create(name, "test").unwrap());
            store.settings.signaling_server = base.clone();
            store.settings.group_alerts = GroupAlerts::Enabled;
            store
        };
        let owner = profile("Primary");
        let linked = profile("Linked");
        let sender = group_config(&profile("Friend")).unwrap();
        let key = owner.identity.as_ref().unwrap().public_key();
        let binary = std::env::current_exe()
            .unwrap()
            .parent()
            .unwrap()
            .parent()
            .unwrap()
            .join("clarity-server.exe");
        let mut server = Server(
            Command::new(binary)
                .env_clear()
                .env("SystemRoot", std::env::var_os("SystemRoot").unwrap())
                .env("APP_BIND_ADDRESS", addr.to_string())
                .env("PUBLIC_BASE_URL", base)
                .env("GROUPS_CREATOR_KEY", group_creator_key(key))
                .env("GROUPS_DB_PATH", dir.join("groups.db"))
                .env("GROUPS_GIFS", "off")
                .current_dir(dir)
                .spawn()
                .expect("build clarity-server before the tray test"),
        );
        let deadline = Instant::now() + Duration::from_secs(8);
        while std::net::TcpStream::connect(addr).is_err() {
            assert!(server.0.try_wait().unwrap().is_none() && Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(50));
        }
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let issue = |cmd| {
            runtime
                .block_on(group_command(group_config(&owner).unwrap(), cmd))
                .unwrap()
        };
        let GroupReply::Snapshot { groups } = issue(GroupCommand::Create {
            name: "Test".into(),
        }) else {
            panic!()
        };
        let group_id = groups[0].id.clone();
        let channel_id = groups[0]
            .channels
            .iter()
            .find(|c| c.kind == ChannelKind::Text)
            .unwrap()
            .id
            .clone();
        issue(GroupCommand::LinkDevice {
            public_key: group_creator_key(linked.identity.as_ref().unwrap().public_key()),
        });
        let GroupReply::InviteCreated { token, .. } = issue(GroupCommand::CreateInvite {
            group_id: group_id.clone(),
            ttl_seconds: 3600,
        }) else {
            panic!()
        };
        let name = "Friend".into();
        // The app shares the name by itself once it is in a group.
        for command in [
            GroupCommand::Redeem { token },
            GroupCommand::SetProfile { name },
        ] {
            runtime
                .block_on(group_command(sender.clone(), command))
                .unwrap();
        }
        let mut other = Groups::default();
        other.bind(&linked);
        other.use_account(Some(key));
        Self {
            _server: server,
            runtime,
            readers: [(Groups::default(), owner), (other, linked)],
            sender,
            group_id,
            channel_id,
            step: Step::Minimize,
        }
    }

    fn post(&self) {
        self.runtime
            .block_on(group_command(
                self.sender.clone(),
                GroupCommand::PostMessage {
                    group_id: self.group_id.clone(),
                    channel_id: self.channel_id.clone(),
                    body: "Private test text".into(),
                    nonce: uuid::Uuid::new_v4().to_string(),
                    reply_to: None,
                },
            ))
            .unwrap();
    }

    pub(crate) fn poll(&mut self, ctx: &egui::Context, minimized: bool) -> bool {
        use alerts::Monitor::{Following, Standby};
        if minimized {
            self.step = Step::Subscribe;
        }
        if matches!(self.step, Step::Minimize) {
            return false;
        }
        let [(first, a), (second, b)] = &mut self.readers;
        let active = first.check_alerts(ctx, a, self.runtime.handle());
        // Establish the primary's baseline before connecting the competing reader.
        let backup = (!matches!(self.step, Step::Subscribe)
            || matches!(first.alerts, Following(..)))
            && second.check_alerts(ctx, b, self.runtime.handle());
        match (active, backup, &self.step) {
            (true, false, Step::FirstPost) => {
                a.settings.group_alerts = GroupAlerts::Quiet;
                self.step = Step::Handoff;
                ctx.request_repaint();
                return true;
            }
            (false, true, Step::SecondPost) => {
                self.step = Step::Done;
                return true;
            }
            (false, false, Step::Subscribe) if matches!(second.alerts, Standby(_)) => {
                self.post();
                self.step = Step::FirstPost;
            }
            (false, false, Step::Handoff) if matches!(second.alerts, Following(..)) => {
                self.post();
                self.step = Step::SecondPost;
            }
            (false, false, _) => {}
            _ => panic!("duplicate, replayed or misdirected notice"),
        }
        false
    }
}

/// One reader with a page of the app on screen.
pub(crate) struct Desktop {
    pub groups: Groups,
    store: Store,
    runtime: Handle,
}

pub(crate) fn desktop(
    (groups, store): (Groups, Store),
    runtime: &Handle,
    shown: Shown,
) -> Bench<Desktop> {
    let state = Desktop {
        groups,
        store,
        runtime: runtime.clone(),
    };
    Bench::new(state, move |ui, desktop| {
        let (ctx, pal) = (ui.ctx().clone(), Palette::clarity());
        let Desktop {
            groups,
            store,
            runtime,
        } = desktop;
        let with = Drive {
            store,
            runtime: Some(runtime),
            shown,
            keys: false,
        };
        groups.drive(&ctx, with);
        match shown {
            Shown::Account(section) => groups.account_section(ui, &pal, store, section),
            _ => groups.page(ui, &pal, store),
        }
        groups.layers(&ctx, &pal, store, &mut Default::default());
    })
}

/// Draws until the server has answered.
pub(crate) fn wait(bench: &mut Bench<Desktop>, name: &str) {
    until(bench, name, |bench| bench.has(name));
}

pub(crate) fn until(
    bench: &mut Bench<Desktop>,
    what: &str,
    ready: impl Fn(&Bench<Desktop>) -> bool,
) {
    let end = Instant::now() + Duration::from_secs(10);
    while !ready(bench) {
        assert!(
            Instant::now() < end,
            "no {what:?} among {:?}",
            bench.names()
        );
        std::thread::sleep(Duration::from_millis(20));
        bench.step(vec![]);
    }
    // Let it settle where it is.
    bench.step(vec![]);
}

#[test]
#[ignore = "requires a disposable profile and local clarity-server"]
fn creation_form_tracks_the_active_device_and_keeps_invitations_visible() {
    if run_in_disposable_profile() {
        return;
    }
    let fixture = Fixture::new();
    let check = |bench: &mut Bench<Desktop>, allowed: bool| {
        bench.state.groups.open_add();
        let until = Instant::now() + Duration::from_secs(10);
        loop {
            bench.step(vec![]);
            let offered = bench.has("Create a group");
            assert!(allowed || !offered);
            if bench.state.groups.loaded() && bench.has("Join a group") && offered == allowed {
                break;
            }
            assert!(Instant::now() < until, "expected creation {allowed}");
            std::thread::sleep(Duration::from_millis(20));
        }
    };
    let runtime = fixture.runtime.handle();
    let [owner, linked] = fixture.readers;
    check(&mut desktop(owner, runtime, Shown::Groups), true);
    let mut linked = desktop(linked, runtime, Shown::Groups);
    check(&mut linked, false);
    linked.state.groups.use_account(None);
    check(&mut linked, false);
}

#[test]
#[ignore = "requires a disposable profile and local clarity-server"]
fn a_link_brings_in_a_friend_and_another_one_a_second_device() {
    if run_in_disposable_profile() {
        return;
    }
    let fixture = Fixture::new();
    let runtime = fixture.runtime.handle();
    let [owner, _] = fixture.readers;
    let server = owner.1.settings.signaling_server.clone();
    let account = owner.1.identity.as_ref().unwrap().public_key();
    // Somebody new follows a link that they pasted.
    let follow = |name: &str, link: &str| {
        let mut store = Store::open().unwrap();
        store.identity = Some(Identity::create(name, "").unwrap());
        store.settings.signaling_server = server.clone();
        let mut bench = desktop((Groups::default(), store), runtime, Shown::Groups);
        match Pasted::read(link, &server) {
            Some(Pasted::Group(code)) => bench.state.groups.open_invitation(code),
            Some(Pasted::Device(code)) => bench.state.groups.offer_device_code(code),
            other => panic!("{other:?} is what {link} opens"),
        }
        bench
    };
    let copied = |bench: &mut Bench<Desktop>| {
        wait(bench, "Copy link");
        bench.click("Copy link");
        bench.copied().expect("a link").to_owned()
    };

    let mut owner = desktop(owner, runtime, Shown::Groups);
    until(&mut owner, "a name for others", |bench| {
        let groups = bench.state.groups.roster();
        let mut members = groups.iter().flat_map(|group| &group.members);
        members.any(|member| member.name.as_deref() == Some("Primary"))
    });
    owner.state.groups.invite(&fixture.group_id);
    let link = copied(&mut owner);
    let mut friend = follow("Robin", &link);
    wait(&mut friend, "Primary invited you to Test");
    assert!(friend.state.groups.roster().is_empty(), "only looked at");
    friend.click("Join group");
    until(&mut friend, "group", |bench| {
        let place = bench.state.groups.place();
        matches!(place, Some(Place::Group { .. })) && !bench.state.groups.roster().is_empty()
    });
    let mut late = follow("Kim", &link);
    wait(&mut late, "This invitation no longer works");

    let devices = Shown::Account(AccountSection::Devices);
    let Desktop { groups, store, .. } = owner.state;
    let mut owner = desktop((groups, store), runtime, devices);
    until(&mut owner, "list", |bench| {
        bench.has("Link a device") && bench.get("Link a device").enabled
    });
    owner.click("Link a device");
    let link = copied(&mut owner);
    let mut second = follow("", &link);
    wait(&mut second, "Link this device");
    assert_eq!(second.state.groups.linked_account(), None, "only asked");
    second.click("Link this device");
    until(&mut second, "group of the other device", |bench| {
        let groups = bench.state.groups.roster();
        groups.iter().any(|group| group.id == fixture.group_id)
    });
    let linked = second.state.groups.linked_account().unwrap();
    assert_eq!(linked.account, group_creator_key(account));
    // The first one looks by itself.
    let name = crate::state::KIND_OF_DEVICE;
    wait(&mut owner, &format!("{name} is linked."));
    owner.click("Done");
    wait(&mut owner, &format!("Remove {name}"));
}

#[test]
#[ignore = "requires a disposable profile and local clarity-server"]
fn device_review_escape_preserves_access_and_explicit_revocation_removes_it() {
    if run_in_disposable_profile() {
        return;
    }
    let fixture = Fixture::new();
    let runtime = fixture.runtime.handle();
    let [owner, linked] = fixture.readers;
    let config = group_config(&owner.1).unwrap();
    let count = || {
        let list = group_command(config.clone(), GroupCommand::ListDevices);
        let GroupReply::Devices { public_keys, .. } = runtime.block_on(list).unwrap() else {
            panic!()
        };
        public_keys.len()
    };
    let mut bench = desktop(owner, runtime, Shown::Account(AccountSection::Devices));
    let key = linked.1.identity.as_ref().unwrap().public_key();
    let remove = format!("Remove {}", clarity_protocol::code::encode(&key));
    wait(&mut bench, &remove);
    bench.click(&remove);
    wait(&mut bench, "Remove device");
    bench.key(egui::Key::Escape);
    bench.step(vec![]);
    assert!(!bench.has("Remove device"));
    assert_eq!(count(), 1);
    bench.click(&remove);
    wait(&mut bench, "Remove device");
    bench.click("Remove device");
    until(&mut bench, "shorter list", |bench| !bench.has(&remove));
    assert!(!bench.has("Remove device"));
    assert_eq!(count(), 0);
}

#[test]
#[ignore = "requires a disposable profile and local clarity-server"]
fn direct_request_offers_block_before_consent_and_chat_opens_only_after_accepting() {
    if run_in_disposable_profile() {
        return;
    }
    let fixture = Fixture::new();
    let runtime = fixture.runtime.handle();
    let [owner, _] = fixture.readers;
    let command = GroupCommand::RequestDirect {
        group_id: fixture.group_id.clone(),
        code: owner.1.identity.as_ref().unwrap().friend_code(),
    };
    runtime
        .block_on(group_command(fixture.sender.clone(), command))
        .unwrap();
    let mut bench = desktop(owner, runtime, Shown::Groups);
    let until = Instant::now() + Duration::from_secs(10);
    let id = loop {
        if let Some(row) = bench.state.groups.directs().first() {
            break row.group.clone();
        }
        assert!(Instant::now() < until, "the request never came");
        std::thread::sleep(Duration::from_millis(20));
        bench.step(vec![]);
    };
    bench.state.groups.open_direct(&id);
    let composer = "Message Friend";
    wait(&mut bench, "Accept");
    assert!(!bench.has(composer));
    bench.click("More");
    wait(&mut bench, "Block Friend");
    bench.key(egui::Key::Escape);
    bench.click("Accept");
    wait(&mut bench, composer);
    assert_eq!(bench.focused(), composer);
    let groups = &bench.state.groups;
    let roster = groups.roster();
    let channel = roster.iter().find_map(direct::channel).unwrap();
    assert!(groups.chats.showing(&id, &channel.id));
    assert!(!bench.has("Accept"));
}
