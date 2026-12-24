use anyhow::{Context, Result, bail, ensure};
use eframe::egui;
use sha2::{Digest, Sha256};
use std::{
    env, fs,
    io::Write,
    os::windows::{ffi::OsStringExt, fs::OpenOptionsExt, process::CommandExt},
    path::{Path, PathBuf},
    process::Command,
    sync::mpsc::{self, Receiver, Sender},
    time::Duration,
};
use windows_sys::Win32::{System::Threading::CREATE_NO_WINDOW, UI::Controls::Dialogs::*};

const ROOT: &str = "GSTREAMER_1_0_ROOT_MSVC_X86_64";
const URL: &str = "https://gstreamer.freedesktop.org/pkg/windows/1.28.9/msvc/gstreamer-1.0-msvc-x86_64-1.28.9.exe";
const SIZE: u64 = 541_131_503;
const SHA256: &str = "ce4008705e8c6fe92803535b82fb3d6551e183f438e6ef26682ac4d0aca61076";

fn preference() -> Result<PathBuf> {
    Ok(dirs::data_local_dir()
        .context("Missing LocalAppData")?
        .join(r"Clarity\gstreamer-root.txt"))
}

// The installer updates the registry, but our environment is a pre-install snapshot.
fn registered_root(machine: bool) -> Option<PathBuf> {
    use windows_sys::Win32::System::Registry::*;
    let (key, subkey) = if machine {
        (
            HKEY_LOCAL_MACHINE,
            r"SYSTEM\CurrentControlSet\Control\Session Manager\Environment",
        )
    } else {
        (HKEY_CURRENT_USER, "Environment")
    };
    let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<_>>();
    let mut buf = vec![0u16; 32768];
    let mut bytes = (buf.len() * 2) as u32;
    // SAFETY: null-terminated names, writable buffer with size in bytes.
    let status = unsafe {
        RegGetValueW(
            key,
            wide(subkey).as_ptr(),
            wide(ROOT).as_ptr(),
            RRF_RT_REG_SZ,
            std::ptr::null_mut(),
            buf.as_mut_ptr().cast(),
            &mut bytes,
        )
    };
    (status == 0).then(|| {
        PathBuf::from(std::ffi::OsString::from_wide(
            &buf[..(bytes as usize / 2).saturating_sub(1)],
        ))
    })
}

fn candidates() -> Vec<PathBuf> {
    let mut paths = vec![];
    if let Ok(path) = preference().and_then(|p| Ok(fs::read_to_string(p)?)) {
        paths.push(PathBuf::from(path.trim()));
    }
    paths.extend(env::var_os(ROOT).map(PathBuf::from));
    paths.extend(registered_root(false));
    paths.extend(registered_root(true));
    for base in [
        env::var_os("ProgramFiles").map(PathBuf::from),
        dirs::data_local_dir().map(|p| p.join("Programs")),
    ]
    .into_iter()
    .flatten()
    {
        paths.push(base.join(r"gstreamer\1.0\msvc_x86_64"));
    }
    paths
}

fn program(root: &Path, name: &str) -> Result<Command> {
    let mut cmd = Command::new(env::current_exe()?.with_file_name(name));
    let inherited = env::var_os("PATH").unwrap_or_default();
    cmd.current_dir(root.join("bin"))
        .env(ROOT, root)
        .env(
            "PATH",
            env::join_paths(std::iter::once(root.join("bin")).chain(env::split_paths(&inherited)))?,
        )
        .env(
            "GST_PLUGIN_SYSTEM_PATH_1_0",
            root.join(r"lib\gstreamer-1.0"),
        )
        .env(
            "GST_PLUGIN_SCANNER_1_0",
            root.join(r"libexec\gstreamer-1.0\gst-plugin-scanner.exe"),
        )
        .env_remove("GST_PLUGIN_PATH")
        .env_remove("GST_PLUGIN_PATH_1_0");
    Ok(cmd)
}

fn probe(paths: Vec<PathBuf>) -> Result<PathBuf> {
    let mut seen = std::collections::HashSet::new();
    let mut reason = "No compatible GStreamer installation found.".to_string();
    for root in paths {
        if !root.is_absolute()
            || !seen.insert(root.clone())
            || !root.join(r"bin\gstreamer-1.0-0.dll").is_file()
            || !root.join(r"bin\gstwebrtc-1.0-0.dll").is_file()
            || !root
                .join(r"libexec\gstreamer-1.0\gst-plugin-scanner.exe")
                .is_file()
        {
            continue;
        }
        let output = program(&root, "clarity.exe")?
            .arg("check-runtime")
            .creation_flags(CREATE_NO_WINDOW)
            .output()?;
        if output.status.success() {
            return Ok(root);
        }
        reason = format!(
            "{} failed the media check ({}). {}",
            root.display(),
            output.status,
            String::from_utf8_lossy(&output.stderr)
                .lines()
                .last()
                .unwrap_or_default()
        );
    }
    bail!("{reason}")
}

fn launch(root: &Path) -> Result<()> {
    program(root, "clarity-gui.exe")?
        .args(env::args_os().skip(1))
        .spawn()
        .context("Cannot start Clarity")?;
    Ok(())
}

fn select_runtime() -> Option<PathBuf> {
    let mut path = vec![0u16; 32768];
    let mut dialog = OPENFILENAMEW {
        lStructSize: size_of::<OPENFILENAMEW>() as u32,
        lpstrTitle: windows_sys::w!(
            "Select gstreamer-1.0-0.dll in your trusted GStreamer bin folder"
        ),
        lpstrFilter: windows_sys::w!("GStreamer runtime\0gstreamer-1.0-0.dll\0"),
        lpstrFile: path.as_mut_ptr(),
        nMaxFile: path.len() as u32,
        Flags: OFN_NOCHANGEDIR | OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST,
        ..Default::default()
    };
    // SAFETY: dialog strings and output buffer live through this synchronous call.
    if unsafe { GetOpenFileNameW(&mut dialog) } == 0 {
        return None;
    }
    let end = path.iter().position(|c| *c == 0)?;
    let file = PathBuf::from(std::ffi::OsString::from_wide(&path[..end]));
    Some(file.parent()?.parent()?.to_owned())
}

fn verify(size: u64, digest: Sha256) -> Result<()> {
    ensure!(
        size == SIZE && format!("{:x}", digest.finalize()) == SHA256,
        "Installer verification failed. Nothing was run."
    );
    Ok(())
}

async fn download(path: &Path, tx: &Sender<Event>) -> Result<()> {
    let mut response = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(1800))
        .read_timeout(Duration::from_secs(60))
        .build()?
        .get(URL)
        .send()
        .await?;
    ensure!(
        response.status() == reqwest::StatusCode::OK,
        "Download failed ({})",
        response.status()
    );
    let mut file = fs::File::create_new(path)?;
    let mut digest = Sha256::new();
    let mut received = 0;
    while let Some(chunk) = response.chunk().await? {
        let before = received / 1_000_000;
        received += chunk.len() as u64;
        ensure!(received <= SIZE, "Unexpected installer size");
        file.write_all(&chunk)?;
        digest.update(&chunk);
        if received / 1_000_000 != before {
            ensure!(tx.send(Event::Bytes(received)).is_ok(), "Setup closed");
        }
    }
    file.sync_all()?;
    verify(received, digest)
}

// Keep a read-only handle open through execution so the bytes verified on
// disk cannot be replaced between checking the digest and starting setup.
fn verified_installer(path: &Path) -> Result<fs::File> {
    const FILE_SHARE_READ: u32 = 1;
    let mut file = fs::OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .open(path)?;
    ensure!(file.metadata()?.len() == SIZE, "Unexpected installer size");
    let mut hash = Sha256::new();
    let size = std::io::copy(&mut file, &mut hash)?;
    verify(size, hash)?;
    Ok(file)
}

fn install(tx: &Sender<Event>) -> Result<PathBuf> {
    let temp = tempfile::tempdir()?;
    let path = temp.path().join("gstreamer-1.28.9.exe");
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?
        .block_on(download(&path, tx))?;
    let _verified = verified_installer(&path)?;
    ensure!(tx.send(Event::Installing).is_ok(), "Setup closed");
    let status = Command::new(&path)
        .current_dir(temp.path())
        .arg("/NORESTART")
        .status()?;
    ensure!(
        status.success(),
        "GStreamer setup cancelled or failed ({status})."
    );
    ensure!(tx.send(Event::Checking).is_ok(), "Setup closed");
    probe(candidates())
}

enum Event {
    Start(Receiver<Event>),
    Bytes(u64),
    Installing,
    Checking,
    Finished(Result<PathBuf>),
    Launched,
}

/// Choose accepts a download or a selected runtime. Working owns the sole
/// reply channel for that attempt. Progress, installer and probe updates
/// cannot cross attempts. Failure returns to Choose. Ready requests launch,
/// which enters terminal Launched on success or returns to Choose on error. Closing
/// the window terminates setup without launching the desktop.
enum Setup {
    Choose(String),
    Working(Phase, Receiver<Event>),
    Ready(PathBuf),
    Launched,
}

enum Phase {
    Download(u64),
    Installer,
    Probe,
}

impl Setup {
    fn transition(&mut self, event: Event) {
        match (&mut *self, event) {
            (Self::Ready(_), Event::Launched) => *self = Self::Launched,
            (Self::Choose(_), Event::Start(rx)) => *self = Self::Working(Phase::Download(0), rx),
            (Self::Working(Phase::Download(n), _), Event::Bytes(bytes)) => *n = bytes,
            (Self::Working(phase @ Phase::Download(_), _), Event::Installing) => {
                *phase = Phase::Installer
            }
            (Self::Working(phase, _), Event::Checking) => *phase = Phase::Probe,
            (Self::Working(_, _), Event::Finished(Ok(root))) => *self = Self::Ready(root),
            (Self::Working(_, _) | Self::Ready(_), Event::Finished(Err(e))) => {
                *self = Self::Choose(format!("{e:#}"))
            }
            _ => {}
        }
    }

    fn start(&mut self, selected: Option<PathBuf>) {
        let (tx, rx) = mpsc::channel();
        self.transition(Event::Start(rx));
        if selected.is_some() {
            self.transition(Event::Checking);
        }
        std::thread::spawn(move || {
            let result = match selected {
                Some(path) => probe(vec![path]),
                None => install(&tx),
            };
            let _ = tx.send(Event::Finished(result));
        });
    }
}

fn remember_and_launch(root: &Path) -> Result<()> {
    let file = preference()?;
    fs::create_dir_all(file.parent().unwrap())?;
    fs::write(file, root.to_str().context("Invalid installation path")?)?;
    launch(root)
}

impl eframe::App for Setup {
    fn ui(&mut self, ui: &mut egui::Ui, _: &mut eframe::Frame) {
        while let Self::Working(_, rx) = self {
            match rx.try_recv() {
                Ok(event) => self.transition(event),
                Err(mpsc::TryRecvError::Empty) => break,
                Err(_) => {
                    self.transition(Event::Finished(Err(anyhow::anyhow!("Setup interrupted"))))
                }
            }
        }
        ui.add_space(14.);
        ui.heading("Set up Clarity Share");
        ui.add_space(10.);
        ui.label(
            "Voice and screen sharing require GStreamer for Windows (MSVC x64, 1.28 or newer).",
        );
        ui.add_space(14.);
        match self {
            Self::Choose(message) => {
                ui.colored_label(ui.visuals().warn_fg_color, &*message);
                ui.add_space(12.);
                ui.label("Download GStreamer 1.28.9 (541 MB) from gstreamer.freedesktop.org and open its installer. Choose the full runtime, then finish setup to start Clarity.");
                ui.add_space(12.);
                if ui.button("Download and install").clicked() {
                    self.start(None);
                } else if ui.button("Select existing installation…").clicked()
                    && let Some(root) = select_runtime()
                {
                    self.start(Some(root));
                }
                ui.label("For an existing installation, select gstreamer-1.0-0.dll in its bin folder. Only select software you trust.");
            }
            Self::Working(phase, _) => {
                ui.ctx().request_repaint_after(Duration::from_millis(100));
                match phase {
                    Phase::Download(n) => {
                        ui.label("Downloading and verifying GStreamer…");
                        ui.add(egui::ProgressBar::new(*n as f32 / SIZE as f32).show_percentage());
                    }
                    Phase::Installer => {
                        ui.label("Complete the GStreamer installer to continue.");
                    }
                    Phase::Probe => {
                        ui.label("Checking the installed media plugins…");
                    }
                }
            }
            Self::Launched => ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close),
            Self::Ready(root) => match remember_and_launch(root) {
                Ok(()) => {
                    self.transition(Event::Launched);
                    ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
                }
                Err(e) => self.transition(Event::Finished(Err(e))),
            },
        }
    }
}

pub fn run() -> eframe::Result {
    let result = if env::args_os().nth(1).is_some_and(|a| a == "--setup") {
        Err(anyhow::anyhow!("Choose a GStreamer installation."))
    } else {
        probe(candidates())
    };
    if env::args_os()
        .nth(1)
        .is_some_and(|a| a == "--check-runtime")
    {
        std::process::exit(i32::from(result.is_err()));
    }
    let error = match result.and_then(|root| launch(&root)) {
        Ok(()) => return Ok(()),
        Err(e) => e,
    };
    if env::args_os().any(|a| a == "--background") {
        return Ok(());
    }
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_inner_size([500., 350.]),
        ..Default::default()
    };
    eframe::run_native(
        "Clarity Share setup",
        options,
        Box::new(move |_| Ok(Box::new(Setup::Choose(format!("{error:#}"))))),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn download_install_probe_and_launch_failure() {
        let mut state = Setup::Choose(String::new());
        state.transition(Event::Start(mpsc::channel().1));
        state.transition(Event::Bytes(27));
        assert!(matches!(state, Setup::Working(Phase::Download(27), _)));
        state.transition(Event::Installing);
        assert!(matches!(state, Setup::Working(Phase::Installer, _)));
        state.transition(Event::Checking);
        assert!(matches!(state, Setup::Working(Phase::Probe, _)));
        state.transition(Event::Finished(Ok("root".into())));
        assert!(matches!(state, Setup::Ready(_)));
        state.transition(Event::Finished(Err(anyhow::anyhow!("launch"))));
        assert!(matches!(state, Setup::Choose(_)));
    }

    #[test]
    fn successful_launch_is_terminal() {
        let mut state = Setup::Ready("root".into());
        state.transition(Event::Launched);
        state.transition(Event::Start(mpsc::channel().1));
        assert!(matches!(state, Setup::Launched));
    }

    #[test]
    fn failed_attempt_cannot_launch_after_manual_retry() {
        let mut state = Setup::Choose(String::new());
        let (tx, rx) = mpsc::channel();
        state.transition(Event::Start(rx));
        state.transition(Event::Finished(Err(anyhow::anyhow!("offline"))));
        assert!(matches!(state, Setup::Choose(_)));
        state.transition(Event::Start(mpsc::channel().1));
        state.transition(Event::Checking);
        assert!(tx.send(Event::Finished(Ok("stale".into()))).is_err());
        assert!(matches!(state, Setup::Working(Phase::Probe, _)));
    }

    #[test]
    fn invalid_downloads_and_incomplete_installs_are_rejected() {
        assert!(verify(SIZE, Sha256::new()).is_err());
        assert!(verify(0, Sha256::new()).is_err());
        let dir = tempfile::tempdir().unwrap();
        assert!(probe(vec![dir.path().to_owned()]).is_err());
        let file = dir.path().join("installer.exe");
        fs::write(&file, b"partial").unwrap();
        assert!(verified_installer(&file).is_err());
    }

    #[test]
    #[ignore = "downloads the official 541 MB installer without executing it"]
    fn verify_upstream_download() {
        let dir = tempfile::tempdir().unwrap();
        let (tx, _rx) = mpsc::channel();
        tokio::runtime::Runtime::new()
            .unwrap()
            .block_on(download(&dir.path().join("installer.exe"), &tx))
            .unwrap();
        verified_installer(&dir.path().join("installer.exe")).unwrap();
    }
}
