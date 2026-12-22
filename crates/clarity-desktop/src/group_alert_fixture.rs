//! Two real desktop subscribers, one sender and a disposable loopback server.
use super::*;
use clarity_client::presence::group_command;
use clarity_identity::{GroupAlerts, Identity};
use std::process::{Child, Command};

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
        runtime
            .block_on(group_command(
                sender.clone(),
                GroupCommand::Redeem { token },
            ))
            .unwrap();
        let mut other = Groups::default();
        other.select(Some(key));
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
