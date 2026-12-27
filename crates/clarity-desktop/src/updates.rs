//! GitHub updates for per-user Windows installations. A check
//! never needs the signaling server, a profile, or a GitHub account.
mod github;
#[cfg(windows)]
mod windows;

#[cfg(windows)]
pub use windows::install;

use std::{
    path::{Path, PathBuf},
    sync::mpsc::{Receiver, TryRecvError, channel},
    time::{Duration, Instant},
};

use crate::{
    settings::toggle,
    state::{AppState, SessionStart, SettingsSection, Starting},
    theme::Palette,
    ui::{Button, SettingsRow, Tone, banner, settings_group, spinner},
};
use github::{Build, Channel, Package, Version};

const INTERVAL: Duration = Duration::from_secs(12 * 60 * 60);

/// Compare canonical paths. Only one of the two signed installations may
/// claim the running GUI. Unsigned test builds have their own, separate ID.
fn installed_channel(exe: &Path, bin: impl Fn(Channel) -> Option<PathBuf>) -> Option<Channel> {
    if !exe.file_name()?.eq_ignore_ascii_case("clarity-gui.exe") {
        return None;
    }
    let running = exe.parent()?;
    let mut ids = [Channel::Stable, Channel::Preview]
        .into_iter()
        .filter(|&channel| bin(channel).as_deref() == Some(running));
    let channel = ids.next()?;
    ids.next().is_none().then_some(channel)
}

/// The file is deleted on any ordinary exit, even after a cancelled restart.
/// Only the confirmed update path can give ownership to the installer helper.
pub struct Prepared {
    installed: Build,
    package: Package,
    file: tempfile::TempPath,
}

/// From the signed executable, independent of GitHub's filename and tag.
struct SetupInfo {
    version: Version,
    company: String,
    product: String,
    description: String,
    signer: [u8; 32],
}

impl Prepared {
    fn matches(&self, info: &SetupInfo, signer: &[u8; 32]) -> bool {
        let product = self.installed.channel.product();
        // Inno fills the unused space in these PE strings with ASCII spaces.
        // Keep leading spaces, other whitespace and the full names significant.
        self.package.build.channel == self.installed.channel
            && self.package.build.version == info.version
            && info.version > self.installed.version
            && info.company.trim_end_matches(' ') == "Clarity Share"
            && info.product.trim_end_matches(' ') == product
            && info.description.trim_end_matches(' ') == format!("{product} x64 Setup")
            && info.signer == *signer
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Problem {
    Network,
    Limited,
    Metadata,
    Damaged,
    Disk,
    Identity,
    Signature(u32),
    Interrupted,
}

impl Problem {
    fn message(&self) -> String {
        match self {
            Self::Network => "Couldn't reach GitHub. Check your connection and try again.",
            Self::Limited => "GitHub refused the request. Try again later.",
            Self::Metadata => "GitHub didn't return complete release information. Try again later.",
            Self::Damaged => "The download didn't match the release. Nothing was installed.",
            Self::Disk => "Couldn't save the update. Check your free disk space and try again.",
            Self::Identity => {
                "This installer or its publisher doesn't match your copy of Clarity Share."
            }
            Self::Signature(code) => {
                return format!(
                    "Windows couldn't verify the signature (0x{code:08X}). Nothing was installed."
                );
            }
            Self::Interrupted => "The update was interrupted. Try again.",
        }
        .into()
    }
}

pub struct Updates {
    source: Option<Build>,
    phase: Phase,
}

/// Idle, Current or Failed accepts Check → Checking. A check reports Current
/// or Available. Only Available accepts Download → Downloading → Preparing →
/// Ready. Only a confirmed Update takes Ready to Restarting. A successful
/// handoff is terminal. A failed handoff or worker failure enters Failed.
/// Cancelling a leave question keeps Ready. Ordinary quit discards the file.
///
/// Automatic checks are due at start and 12 hours after Current or Failed.
/// Only an enabled preference or a press on Download can start a download.
/// Each worker reports on its own channel. The receiver moves with the work
/// and is dropped on completion, so an old answer cannot affect a retry.
#[derive(Default)]
enum Phase {
    #[default]
    Idle,
    Checking(Receiver<Report>),
    Current(Instant),
    Available(Package),
    Downloading {
        version: Version,
        percent: u8,
        reply: Receiver<Report>,
    },
    Preparing {
        version: Version,
        reply: Receiver<Report>,
    },
    Ready(Prepared),
    Restarting,
    Failed(Problem, Instant),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Action {
    Check,
    Download,
}

enum Work {
    Check,
    Download(Package),
}

enum Report {
    Checked(Option<Package>),
    Downloaded(u8),
    Preparing,
    Ready(Prepared),
    Failed(Problem),
}

impl Phase {
    fn automatic(&self, now: Instant) -> Option<Action> {
        match self {
            Self::Idle => Some(Action::Check),
            Self::Current(due) | Self::Failed(_, due) if *due <= now => Some(Action::Check),
            Self::Available(_) => Some(Action::Download),
            _ => None,
        }
    }

    fn start(&mut self, action: Action, reply: Receiver<Report>) -> Option<Work> {
        match (&*self, action) {
            (Self::Idle | Self::Current(_) | Self::Failed(..), Action::Check) => {
                *self = Self::Checking(reply);
                Some(Work::Check)
            }
            (Self::Available(package), Action::Download) => {
                let package = package.clone();
                *self = Self::Downloading {
                    version: package.build.version,
                    percent: 0,
                    reply,
                };
                Some(Work::Download(package))
            }
            _ => None,
        }
    }

    fn receive(&mut self, report: Report, now: Instant) {
        use Phase::*;
        let before = std::mem::take(self);
        *self = match (before, report) {
            (Checking(_), Report::Checked(None)) => Current(now + INTERVAL),
            (Checking(_), Report::Checked(Some(package))) => Available(package),
            (
                Downloading {
                    version,
                    percent,
                    reply,
                },
                Report::Downloaded(n),
            ) => Downloading {
                version,
                percent: percent.max(n),
                reply,
            },
            (Downloading { version, reply, .. }, Report::Preparing) => Preparing { version, reply },
            (Preparing { version, .. }, Report::Ready(setup))
                if setup.package.build.version == version =>
            {
                Ready(setup)
            }
            (
                Checking(_) | Downloading { .. } | Preparing { .. } | Restarting,
                Report::Failed(why),
            ) => Failed(why, now + INTERVAL),
            (same, _) => same,
        };
    }

    fn take_ready(&mut self) -> Option<Prepared> {
        match std::mem::replace(self, Self::Restarting) {
            Self::Ready(setup) => Some(setup),
            before => {
                *self = before;
                None
            }
        }
    }

    fn poll(&mut self, now: Instant) {
        while let Self::Checking(reply)
        | Self::Downloading { reply, .. }
        | Self::Preparing { reply, .. } = self
        {
            let report = match reply.try_recv() {
                Ok(report) => report,
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => Report::Failed(Problem::Interrupted),
            };
            self.receive(report, now);
        }
    }
}

impl Work {
    /// The app's signaling runtime has one thread. Give the worker its own
    /// runtime so hashing, writes and Authenticode never block a live call.
    #[cfg(windows)]
    fn execute(self, installed: Build, report: impl Fn(Report)) -> Result<Report, Problem> {
        let signer = windows::installed_signer(installed)?;
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|_| Problem::Interrupted)?;
        let Work::Download(package) = self else {
            return runtime
                .block_on(github::check(installed))
                .map(Report::Checked);
        };
        let file = runtime.block_on(github::download(&package, &std::env::temp_dir(), |n| {
            report(Report::Downloaded(n))
        }))?;
        report(Report::Preparing);
        let setup = Prepared {
            installed,
            package,
            file,
        };
        windows::verify(&setup, &signer)?;
        Ok(Report::Ready(setup))
    }

    // Headless UI tests on other platforms have no Windows installation.
    #[cfg(not(windows))]
    fn execute(self, _: Build, _: impl Fn(Report)) -> Result<Report, Problem> {
        Err(Problem::Identity)
    }
}

impl Updates {
    pub fn new() -> Self {
        #[cfg(windows)]
        let source = windows::source();
        #[cfg(not(windows))]
        let source = None;
        Self {
            source,
            phase: Phase::Idle,
        }
    }

    pub fn version(&self) -> String {
        match self.source {
            None => env!("CARGO_PKG_VERSION").to_owned(),
            Some(Build {
                version,
                channel: Channel::Preview,
            }) => format!("{version} · Preview"),
            Some(Build { version, .. }) => version.to_string(),
        }
    }

    pub fn handoff(&mut self, send: &std::sync::mpsc::Sender<Prepared>) -> bool {
        let Some(setup) = self.phase.take_ready() else {
            return false;
        };
        if send.send(setup).is_err() {
            self.phase
                .receive(Report::Failed(Problem::Interrupted), Instant::now());
            return false;
        }
        true
    }

    fn start(&mut self, ctx: &egui::Context, action: Action) {
        let Some(installed) = self.source else {
            return;
        };
        let (send, reply) = channel();
        let Some(work) = self.phase.start(action, reply) else {
            return;
        };
        let ctx = ctx.clone();
        // Spawn failure disconnects the channel and is reported by poll.
        let _ = std::thread::Builder::new()
            .name("clarity-update".into())
            .spawn(move || {
                let report = |message| {
                    let _ = send.send(message);
                    ctx.request_repaint();
                };
                let result = work.execute(installed, report);
                report(result.unwrap_or_else(Report::Failed));
            });
    }

    pub fn drive(&mut self, ctx: &egui::Context, automatic: bool) {
        if self.source.is_none() {
            return;
        }
        let now = Instant::now();
        self.phase.poll(now);
        if automatic {
            if let Some(action) = self.phase.automatic(now) {
                self.start(ctx, action);
            } else if let Phase::Current(due) | Phase::Failed(_, due) = self.phase {
                ctx.request_repaint_after(due.saturating_duration_since(now));
            }
        }
    }
}

/// A download may finish while the user is elsewhere. Leave calls and rooms alone.
pub fn notice(ui: &mut egui::Ui, pal: &Palette, state: &mut AppState) {
    if let Phase::Ready(setup) = &state.updates.phase {
        let version = setup.package.build.version;
        let message = format!("Clarity Share {version} is ready to install.");
        if banner(ui, pal, Tone::Info, &message, Some("View update")).is_some_and(|r| r.clicked()) {
            state.open_settings(SettingsSection::About);
        }
    }
}

pub fn settings(ui: &mut egui::Ui, pal: &Palette, state: &mut AppState) {
    let Some(installed) = state.updates.source else {
        return;
    };
    let title = match installed.channel {
        Channel::Preview => "Preview releases",
        Channel::Stable => "Stable releases",
    };
    settings_group(ui, pal, Some("Updates"), |ui| {
        let row = SettingsRow::new(title);
        let mut action = None;
        let mut restart = false;
        match &state.updates.phase {
            phase @ (Phase::Idle | Phase::Current(_) | Phase::Failed(..)) => {
                let message;
                let (row, button) = match phase {
                    Phase::Failed(why, _) => {
                        message = why.message();
                        (row.wrong(Some(&message)), "Try again")
                    }
                    Phase::Current(_) => {
                        (row.news("No newer version found on GitHub."), "Check again")
                    }
                    _ => (
                        row.sub("Check GitHub for a newer version."),
                        "Check for updates",
                    ),
                };
                if row.show(ui, pal, |ui| {
                    Button::neutral(button).show(ui, pal).clicked()
                }) {
                    action = Some(Action::Check);
                }
            }
            Phase::Checking(_) => {
                row.news("Checking GitHub…")
                    .show(ui, pal, |ui| spinner(ui, pal, 16.0));
            }
            Phase::Available(package) => {
                let version = package.build.version;
                let mb = package.size.div_ceil(1_000_000);
                let sub = format!("Version {version} is available ({mb} MB).");
                if row.news(&sub).show(ui, pal, |ui| {
                    Button::primary("Download update").show(ui, pal).clicked()
                }) {
                    action = Some(Action::Download);
                }
            }
            Phase::Downloading {
                version, percent, ..
            } => {
                let sub = format!("Downloading version {version}… {percent}%");
                row.sub(&sub).show(ui, pal, |ui| spinner(ui, pal, 16.0));
            }
            Phase::Preparing { version, .. } => {
                let sub = format!("Verifying and preparing version {version}…");
                row.news(&sub).show(ui, pal, |ui| spinner(ui, pal, 16.0));
            }
            Phase::Ready(setup) => {
                let version = setup.package.build.version;
                let sub = format!(
                    "Version {version} is ready. Quitting without updating discards the download."
                );
                restart = row.news(&sub).show(ui, pal, |ui| {
                    Button::primary("Restart and update")
                        .show(ui, pal)
                        .clicked()
                });
            }
            Phase::Restarting => {
                row.news("Closing Clarity Share…")
                    .show(ui, pal, |ui| spinner(ui, pal, 16.0));
            }
        }
        if let Some(action) = action {
            state.updates.start(ui.ctx(), action);
        }
        if restart {
            state.starting = Starting::Asked(SessionStart::Update);
        }
        let sub =
            "Check GitHub at startup and every 12 hours. Choose Restart and update to install.";
        if toggle(
            ui,
            pal,
            "Download updates automatically",
            sub,
            &mut state.store.settings.automatic_updates,
        ) {
            state.save_settings();
        }
    });
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::{groups::demo::Profile, state::Screen, ui::testing::Bench};
    use clarity_identity::Store;

    fn prepared() -> Prepared {
        Prepared {
            installed: Build {
                channel: Channel::Preview,
                version: Version([0, 1, 0, 38]),
            },
            package: github::example(),
            file: tempfile::NamedTempFile::new().unwrap().into_temp_path(),
        }
    }

    pub fn ready() -> Updates {
        let setup = prepared();
        Updates {
            source: Some(setup.installed),
            phase: Phase::Ready(setup),
        }
    }

    #[test]
    fn only_one_registered_directory_can_claim_the_running_gui() {
        let stable = Path::new("stable/bin");
        let preview = Path::new("preview/bin");
        let lookup = |channel| {
            Some(match channel {
                Channel::Stable => stable.to_owned(),
                Channel::Preview => preview.to_owned(),
            })
        };
        let identify = |path: &str| installed_channel(Path::new(path), lookup);
        assert_eq!(
            identify("stable/bin/clarity-gui.exe"),
            Some(Channel::Stable)
        );
        assert_eq!(
            identify("preview/bin/CLARITY-GUI.EXE"),
            Some(Channel::Preview)
        );
        assert_eq!(identify("unsigned/bin/clarity-gui.exe"), None);
        assert_eq!(identify("stable/bin/clarity.exe"), None);
        assert_eq!(identify("preview/bin/copy/clarity-gui.exe"), None);
        let gui = stable.join("clarity-gui.exe");
        assert_eq!(installed_channel(&gui, |_| None), None);
        assert_eq!(installed_channel(&gui, |_| Some(stable.to_owned())), None);
    }

    fn preview_info() -> SetupInfo {
        SetupInfo {
            version: Version([0, 1, 0, 39]),
            company: "Clarity Share".into(),
            product: "Clarity Share (Development)".into(),
            description: "Clarity Share (Development) x64 Setup".into(),
            signer: [1; 32],
        }
    }

    #[test]
    fn inno_setup_padding_is_allowed_only_at_the_end_of_the_three_pe_strings() {
        let setup = prepared();
        let mut info = preview_info();
        info.company.push_str("    ");
        info.product.push_str("        ");
        info.description.push_str("     ");
        assert!(setup.matches(&info, &[1; 32]));
        info.description.push('\t');
        assert!(!setup.matches(&info, &[1; 32]));
        info.description.pop();
        info.company.insert(0, ' ');
        assert!(!setup.matches(&info, &[1; 32]));
        info.company.remove(0);
        info.product.push('!');
        assert!(!setup.matches(&info, &[1; 32]));
    }

    #[test]
    fn only_the_same_signers_exact_newer_setup_matches() {
        let mut setup = prepared();
        let mut info = preview_info();
        assert!(setup.matches(&info, &[1; 32]));
        assert!(!setup.matches(&info, &[2; 32]));
        info.version = Version([0, 1, 0, 40]);
        assert!(!setup.matches(&info, &[1; 32]), "wrong tag");
        info.version = setup.package.build.version;
        setup.installed.channel = Channel::Stable;
        info.product = "Clarity Share".into();
        info.description = "Clarity Share x64 Setup".into();
        assert!(!setup.matches(&info, &[1; 32]), "other channel");
        setup.package.build.channel = Channel::Stable;
        assert!(setup.matches(&info, &[1; 32]));
        for revision in [39, 40] {
            setup.installed.version = Version([0, 1, 0, revision]);
            assert!(!setup.matches(&info, &[1; 32]), "not newer");
        }
    }

    #[test]
    fn a_handoff_consumes_the_file_once_and_a_lost_receiver_allows_retry() {
        let mut updates = ready();
        let (send, recv) = channel();
        assert!(updates.handoff(&send));
        assert!(!updates.handoff(&send));
        assert!(matches!(updates.phase, Phase::Restarting));
        let setup = recv.try_recv().unwrap();
        let path = setup.file.to_owned();
        assert!(path.exists());
        drop(setup);
        assert!(!path.exists());
        drop(recv);
        let mut updates = ready();
        assert!(!updates.handoff(&send));
        assert!(matches!(
            updates.phase,
            Phase::Failed(Problem::Interrupted, _)
        ));
        assert!(matches!(
            updates.phase.start(Action::Check, channel().1),
            Some(Work::Check)
        ));
        assert!(!updates.handoff(&send));
    }

    #[test]
    fn a_check_only_offers_the_update_and_each_attempt_owns_its_reply() {
        let now = Instant::now();
        let package = github::example();
        let mut phase = Phase::Idle;
        assert_eq!(phase.automatic(now), Some(Action::Check));
        assert!(phase.start(Action::Download, channel().1).is_none());
        let (check, reply) = channel();
        assert!(matches!(
            phase.start(Action::Check, reply),
            Some(Work::Check)
        ));
        assert!(phase.start(Action::Check, channel().1).is_none());
        assert!(phase.start(Action::Download, channel().1).is_none());
        assert_eq!(phase.automatic(now), None);
        check.send(Report::Checked(Some(package.clone()))).unwrap();
        phase.poll(now);
        assert!(matches!(&phase, Phase::Available(p) if p == &package));
        assert_eq!(phase.automatic(now), Some(Action::Download));
        let (install, reply) = channel();
        assert!(
            matches!(phase.start(Action::Download, reply), Some(Work::Download(p)) if p == package)
        );
        assert!(check.send(Report::Failed(Problem::Network)).is_err());
        assert!(phase.start(Action::Download, channel().1).is_none());
        for report in [
            Report::Downloaded(42),
            Report::Downloaded(12),
            Report::Ready(prepared()),
        ] {
            install.send(report).unwrap();
        }
        phase.poll(now);
        assert!(matches!(phase, Phase::Downloading { percent: 42, .. }));
        install.send(Report::Preparing).unwrap();
        phase.poll(now);
        assert!(matches!(phase, Phase::Preparing { .. }));
        install.send(Report::Ready(prepared())).unwrap();
        phase.poll(now);
        assert!(matches!(&phase, Phase::Ready(s) if s.package == package));
        assert!(phase.start(Action::Check, channel().1).is_none());
        assert_eq!(phase.automatic(now + INTERVAL), None);
    }

    #[test]
    fn current_and_failed_checks_wait_twelve_hours_but_allow_an_immediate_manual_retry() {
        let now = Instant::now();
        let mut phase = Phase::Idle;
        for report in [Report::Checked(None), Report::Failed(Problem::Limited)] {
            assert!(matches!(
                phase.start(Action::Check, channel().1),
                Some(Work::Check)
            ));
            phase.receive(report, now);
            assert_eq!(
                phase.automatic(now + INTERVAL - Duration::from_secs(1)),
                None
            );
            assert_eq!(phase.automatic(now + INTERVAL), Some(Action::Check));
        }
        assert!(matches!(phase, Phase::Failed(Problem::Limited, _)));
        phase.start(Action::Check, channel().1);
        phase.poll(now);
        assert!(matches!(phase, Phase::Failed(Problem::Interrupted, _)));
    }

    #[test]
    fn failed_download_and_verification_never_mark_an_update_ready() {
        let now = Instant::now();
        let mut phase = Phase::Available(github::example());
        let (send, reply) = channel();
        phase.start(Action::Download, reply);
        phase.receive(Report::Failed(Problem::Damaged), now);
        assert!(matches!(phase, Phase::Failed(Problem::Damaged, _)));
        phase.start(Action::Check, channel().1);
        phase.receive(Report::Checked(Some(github::example())), now);
        phase.start(Action::Download, channel().1);
        assert!(send.send(Report::Ready(prepared())).is_err());
        phase.receive(Report::Preparing, now);
        phase.receive(Report::Failed(Problem::Signature(0x800B0109)), now);
        assert!(matches!(&phase, Phase::Failed(why, _) if why.message().contains("0x800B0109")));
    }

    #[test]
    fn automatic_updates_are_opt_in_and_only_for_direct_installs() {
        let ctx = egui::Context::default();
        let version = Version([0, 1, 0, 37]);
        let mut updates = Updates {
            source: None,
            phase: Phase::Idle,
        };
        updates.drive(&ctx, true);
        updates.start(&ctx, Action::Check);
        assert!(matches!(updates.phase, Phase::Idle));
        let mut updates = Updates {
            source: Some(Build {
                channel: Channel::Preview,
                version,
            }),
            phase: Phase::Idle,
        };
        updates.drive(&ctx, false);
        assert!(matches!(updates.phase, Phase::Idle));
        let (send, reply) = channel();
        updates.phase.start(Action::Check, reply);
        send.send(Report::Checked(Some(github::example()))).unwrap();
        updates.drive(&ctx, false);
        assert!(matches!(updates.phase, Phase::Available(_)));
    }

    #[test]
    fn about_shows_the_installed_revision_and_quit_uses_the_usual_confirmation_path() {
        let profile = Profile::new("updates");
        let mut state = AppState::new(profile.store);
        let version = Version([0, 1, 0, 37]);
        state.updates.source = Some(Build {
            channel: Channel::Preview,
            version,
        });
        assert_eq!(state.updates.version(), "0.1.0.37 · Preview");
        state.open_settings(SettingsSection::About);
        let mut bench = Bench::sized(egui::vec2(510., 500.), state, |ui, state| {
            let pal = Palette::clarity();
            if state.on_screen(Screen::Home) {
                notice(ui, &pal, state);
            } else {
                settings(ui, &pal, state);
            }
        });
        assert!(bench.has("Check for updates"));
        assert!(!bench.has("Download update"));
        bench.click("Download updates automatically");
        let saved = Store::open_in(bench.state.store.dir()).unwrap();
        assert!(saved.settings.automatic_updates);
        bench.state.updates.phase = Phase::Available(github::example());
        bench.step(vec![]);
        assert!(bench.has("Download update"));
        assert!(!bench.has("Check for updates"));
        bench.state.updates.phase = Phase::Ready(prepared());
        bench.state.go(Screen::Home);
        bench.step(vec![]);
        bench.click("View update");
        bench.step(vec![]);
        assert_eq!(bench.state.settings.section, SettingsSection::About);
        assert!(matches!(bench.state.starting, Starting::Nothing));
        bench.click("Restart and update");
        assert!(matches!(
            bench.state.starting,
            Starting::Asked(SessionStart::Update)
        ));
    }
}
