//! Finds a GStreamer runtime, checks it with the packaged CLI and starts the app with it.

use super::{copies, job::Contained, setup::Problem};
use anyhow::{Context, Result};
use std::{
    collections::HashSet,
    env, fs,
    io::Read,
    os::windows::ffi::OsStringExt,
    path::{Path, PathBuf},
    process::{Child, Command, ExitStatus, Stdio},
    thread,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Storage::Packaging::Appx::GetCurrentPackageFamilyName,
    System::Registry::{
        HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RRF_SUBKEY_WOW6464KEY,
        RegGetValueW,
    },
};

/// The programs read this too: see `clarity_media::use_runtime`.
const ROOT: &str = "GSTREAMER_1_0_ROOT_MSVC_X86_64";
const REGISTRY: &str = "GST_REGISTRY_1_0";

/// Clarity's folder for this Windows account.
pub fn folder() -> Result<PathBuf> {
    // Lets a development build be tested without touching the real folder.
    #[cfg(debug_assertions)]
    if let Some(folder) = env::var_os("CLARITY_SETUP_FOLDER") {
        return Ok(folder.into());
    }
    let local = dirs::data_local_dir().context("Missing LocalAppData")?;
    Ok(folder_in(&local, package_family().as_deref()))
}

/// Windows redirects what a packaged app writes to AppData into the package's own
/// folder, which it deletes with the app. GStreamer's installer runs outside the
/// package, so it needs that folder's real path.
fn folder_in(local: &Path, family: Option<&str>) -> PathBuf {
    match family {
        Some(family) => local
            .join("Packages")
            .join(family)
            .join(r"LocalCache\Local\Clarity"),
        None => local.join("Clarity"),
    }
}

fn package_family() -> Option<String> {
    let mut name = [0u16; 128];
    let mut length = name.len() as u32;
    // SAFETY: writable buffer with its length in characters.
    let status = unsafe { GetCurrentPackageFamilyName(&mut length, name.as_mut_ptr()) };
    (status == 0).then(|| String::from_utf16_lossy(&name[..length.saturating_sub(1) as usize]))
}

/// Where Clarity installs its own copies. Uninstalling the packaged app removes them.
pub fn own_copies() -> Option<PathBuf> {
    Some(folder().ok()?.join("gstreamer"))
}

/// The installation a person picked by hand.
fn choice() -> Result<PathBuf> {
    Ok(folder()?.join("gstreamer-root.txt"))
}

pub fn remember_choice(root: &Path) -> Result<()> {
    let file = choice()?;
    fs::create_dir_all(file.parent().context("Missing folder")?)?;
    fs::write(file, root.to_str().context("Invalid installation path")?)?;
    Ok(())
}

pub fn forget_choice() {
    if let Ok(file) = choice() {
        let _ = fs::remove_file(file);
    }
}

fn registry(key: HKEY, subkey: &str, name: &str) -> Option<PathBuf> {
    let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<_>>();
    let mut buf = vec![0u16; 32768];
    let mut bytes = (buf.len() * 2) as u32;
    // SAFETY: null-terminated names, writable buffer with its size in bytes.
    let status = unsafe {
        RegGetValueW(
            key,
            wide(subkey).as_ptr(),
            wide(name).as_ptr(),
            RRF_RT_REG_SZ | RRF_SUBKEY_WOW6464KEY,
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

/// Where a runtime may be, best guess first. An older copy of Clarity's own still
/// counts: whether it is good enough is for the check to say.
pub fn candidates() -> Vec<PathBuf> {
    places(own_copies().map_or_else(Vec::new, |base| copies::finished(&base)))
}

/// The registry is read directly, because this process keeps the environment from
/// before an installation.
fn places(own: Vec<PathBuf>) -> Vec<PathBuf> {
    let machine = r"SYSTEM\CurrentControlSet\Control\Session Manager\Environment";
    // The installer records its folder here even for a custom location.
    let installed = r"SOFTWARE\GStreamer1.0\x86_64";
    let chosen = choice().and_then(|file| Ok(fs::read_to_string(file)?));
    let mut paths: Vec<PathBuf> = chosen
        .ok()
        .map(|path| PathBuf::from(path.trim()))
        .into_iter()
        .chain(own)
        .chain(env::var_os(ROOT).map(PathBuf::from))
        .chain(registry(HKEY_CURRENT_USER, "Environment", ROOT))
        .chain(registry(HKEY_LOCAL_MACHINE, machine, ROOT))
        .chain(registry(HKEY_CURRENT_USER, installed, "InstallDir"))
        .chain(registry(HKEY_LOCAL_MACHINE, installed, "InstallDir"))
        .collect();
    for base in [
        env::var_os("ProgramFiles").map(PathBuf::from),
        dirs::data_local_dir().map(|path| path.join("Programs")),
    ]
    .into_iter()
    .flatten()
    {
        paths.push(base.join(r"gstreamer\1.0\msvc_x86_64"));
    }
    paths
}

/// Files that say whether a copy is whole. GStreamer's installer unpacks the Windows
/// plugins for screens and sound last.
pub const NEEDED: [&str; 5] = [
    r"bin\gstreamer-1.0-0.dll",
    r"bin\gstwebrtc-1.0-0.dll",
    r"libexec\gstreamer-1.0\gst-plugin-scanner.exe",
    r"lib\gstreamer-1.0\gstd3d11.dll",
    r"lib\gstreamer-1.0\gstwasapi2.dll",
];

pub fn complete(root: &Path) -> bool {
    NEEDED.iter().all(|file| root.join(file).is_file())
}

/// GStreamer's list of plugins, where Clarity keeps its own. Other programs with
/// their own GStreamer would replace a shared list, and every start would have to
/// rebuild it.
fn plugin_list() -> Result<Option<PathBuf>> {
    Ok(match env::var_os(REGISTRY) {
        Some(_) => None,
        None => Some(folder()?.join("gstreamer-plugins.bin")),
    })
}

fn program(root: &Path, name: &str) -> Result<Command> {
    let mut cmd = Command::new(env::current_exe()?.with_file_name(name));
    cmd.current_dir(root.join("bin"))
        .env(ROOT, root)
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
    if let Some(list) = plugin_list()? {
        cmd.env(REGISTRY, list);
    }
    Ok(cmd)
}

/// The search path for GStreamer's plugin scanner, which the check starts and which
/// runs outside the package. The package carries the Visual C++ runtime for a PC that
/// has none installed. The app does not get this path, because it would pass it on to
/// every program that a person opens from it.
fn scanner_path(root: &Path) -> Result<std::ffi::OsString> {
    let own = env::current_exe()?.parent().map(Path::to_owned);
    let inherited = env::var_os("PATH").unwrap_or_default();
    Ok(env::join_paths(
        std::iter::once(root.join("bin"))
            .chain(own)
            .chain(env::split_paths(&inherited)),
    )?)
}

/// How long the media check may take. The first one lists every plugin, which an
/// old disk and a virus scanner can slow down a lot.
const CHECK: Duration = Duration::from_secs(120);

/// Runs a program to its end and returns what it wrote to stderr. Returns no status
/// when the time was up or the attempt was stopped.
fn finish(
    cmd: &mut Command,
    limit: Duration,
    stopped: &dyn Fn() -> bool,
) -> std::io::Result<(Option<ExitStatus>, String)> {
    let mut program = Contained::start(cmd.stdout(Stdio::null()).stderr(Stdio::piped()))?;
    let mut pipe = program.child.stderr.take().expect("stderr is piped");
    let reader = thread::spawn(move || {
        let mut text = Vec::new();
        let _ = pipe.read_to_end(&mut text);
        String::from_utf8_lossy(&text).into_owned()
    });
    let until = Instant::now() + limit;
    loop {
        if let Some(status) = program.ended()? {
            // A helper it started may still hold the pipe open.
            drop(program);
            return Ok((Some(status), reader.join().unwrap_or_default()));
        }
        if stopped() || Instant::now() > until {
            return Ok((None, String::new()));
        }
        thread::sleep(Duration::from_millis(10));
    }
}

/// Windows' error for a file that a policy refused. Clarity's programs exit with it
/// when that file belongs to GStreamer: see `clarity_media::RuntimeProblem`.
const BLOCKED: i32 = 4551;
/// Exit code of a program that needed such a file before it could run.
const BLOCKED_EXIT: i32 = 0xC0E9_0002_u32 as i32;

pub fn start_problem(error: &std::io::Error, other: fn(String) -> Problem) -> Problem {
    if error.raw_os_error() == Some(BLOCKED) {
        Problem::Blocked(error.to_string())
    } else {
        other(error.to_string())
    }
}

fn exit_problem(code: Option<i32>, text: String, other: fn(String) -> Problem) -> Problem {
    if matches!(code, Some(BLOCKED | BLOCKED_EXIT)) {
        Problem::Blocked(text)
    } else {
        other(text)
    }
}

/// Returns the first candidate that passes the media check, or the most useful
/// reason why none did.
pub fn check(paths: Vec<PathBuf>, stopped: &dyn Fn() -> bool) -> Result<PathBuf, Problem> {
    let own = own_copies();
    let mut seen = HashSet::new();
    let mut problem = Problem::Missing;
    for root in paths {
        if !root.is_absolute() || !seen.insert(root.clone()) || !complete(&root) {
            continue;
        }
        let failed = match &own {
            Some(own) if root.starts_with(own) => Problem::OwnCopy,
            _ => Problem::Unusable,
        };
        let output = program(&root, "clarity.exe").and_then(|mut cmd| {
            cmd.arg("check-runtime").env("PATH", scanner_path(&root)?);
            Ok(finish(&mut cmd, CHECK, stopped)?)
        });
        let found = match output {
            Ok((Some(status), _)) if status.success() => return Ok(root),
            Ok((Some(status), text)) => exit_problem(
                status.code(),
                format!(
                    "{} failed the media check ({status}). {}",
                    root.display(),
                    text.lines().last().unwrap_or_default()
                ),
                failed,
            ),
            Ok((None, _)) if stopped() => return Err(failed("The check was stopped".into())),
            Ok((None, _)) => failed(format!(
                "{} did not finish the media check in {} seconds.",
                root.display(),
                CHECK.as_secs()
            )),
            Err(error) => match error.downcast_ref::<std::io::Error>() {
                Some(io) => start_problem(io, failed),
                None => failed(format!("{error:#}")),
            },
        };
        problem = worse(problem, found);
    }
    // GStreamer remembers plugins that it could not load, also after a policy or a
    // virus scanner allows them again. The next check must look at them afresh.
    if !matches!(problem, Problem::Missing)
        && let Ok(Some(list)) = plugin_list()
    {
        let _ = fs::remove_file(list);
    }
    Err(problem)
}

/// A policy block explains more than a copy that is old or damaged, and the best
/// guess more than a later one.
fn worse(first: Problem, next: Problem) -> Problem {
    match (&first, &next) {
        (Problem::Missing, _) => next,
        (Problem::Blocked(_), _) => first,
        (_, Problem::Blocked(_)) => next,
        _ => first,
    }
}

/// Starts the app and watches its first moments, so a copy of Clarity that dies
/// while loading leads back to setup instead of to nothing at all.
pub fn launch(root: &Path) -> Result<(), Problem> {
    let mut child = program(root, "clarity-gui.exe")
        .map_err(|e| Problem::App(format!("{e:#}")))?
        .args(super::arguments().iter().filter(|arg| *arg != "--setup"))
        .spawn()
        .map_err(|e| start_problem(&e, Problem::App))?;
    survives(&mut child, Duration::from_millis(1500))
}

fn survives(child: &mut Child, time: Duration) -> Result<(), Problem> {
    let until = Instant::now() + time;
    while Instant::now() < until {
        match child.try_wait() {
            // A second copy shows the running one and leaves with 0.
            Ok(Some(status)) if status.success() => return Ok(()),
            Ok(Some(status)) => {
                return Err(exit_problem(
                    status.code(),
                    format!("Clarity Share stopped while starting ({status})"),
                    Problem::App,
                ));
            }
            Ok(None) => thread::sleep(Duration::from_millis(50)),
            Err(error) => return Err(Problem::App(error.to_string())),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::windows::process::CommandExt;
    use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;

    const NEVER: &dyn Fn() -> bool = &|| false;

    fn cmd(script: &str) -> Child {
        Command::new("cmd")
            .args(["/d", "/c", script])
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .unwrap()
    }

    #[test]
    fn a_packaged_clarity_keeps_its_files_where_windows_removes_them() {
        let local = Path::new(r"C:\Users\me\AppData\Local");
        assert_eq!(folder_in(local, None), local.join("Clarity"));
        assert_eq!(
            folder_in(local, Some("ClarityShare.Desktop_1a2b3c")),
            local.join(r"Packages\ClarityShare.Desktop_1a2b3c\LocalCache\Local\Clarity")
        );
        assert_eq!(package_family(), None, "tests run outside a package");
    }

    #[test]
    fn a_check_ends_with_its_time_or_its_attempt() {
        let minute = Duration::from_secs(60);
        for (limit, stopped) in [(Duration::from_millis(200), false), (minute, true)] {
            let started = Instant::now();
            let mut cmd = Command::new("ping");
            cmd.args(["-n", "30", "127.0.0.1"]);
            let (status, _) = finish(&mut cmd, limit, &|| stopped).unwrap();
            assert!(status.is_none());
            assert!(started.elapsed() < Duration::from_secs(10));
        }
        let mut cmd = Command::new("cmd");
        cmd.args(["/d", "/c", "echo reason 1>&2 & exit 3"]);
        let (status, text) = finish(&mut cmd, minute, NEVER).unwrap();
        assert_eq!(status.unwrap().code(), Some(3));
        assert_eq!(text.trim(), "reason");
    }

    #[test]
    fn an_empty_or_incomplete_folder_counts_as_missing() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("bin")).unwrap();
        fs::write(dir.path().join(r"bin\gstreamer-1.0-0.dll"), b"").unwrap();
        for paths in [
            vec![],
            vec!["relative".into()],
            vec![dir.path().join("gone")],
            vec![dir.path().to_owned()],
        ] {
            assert!(matches!(check(paths, NEVER), Err(Problem::Missing)));
        }
    }

    #[test]
    fn a_policy_block_is_told_apart_from_a_broken_copy() {
        for code in [4551, 0xC0E9_0002_u32 as i32] {
            assert!(matches!(
                exit_problem(Some(code), String::new(), Problem::Unusable),
                Problem::Blocked(_)
            ));
        }
        assert!(matches!(
            exit_problem(Some(1), String::new(), Problem::Unusable),
            Problem::Unusable(_)
        ));
        let blocked = std::io::Error::from_raw_os_error(BLOCKED);
        assert!(matches!(
            start_problem(&blocked, Problem::App),
            Problem::Blocked(_)
        ));
        let missing = std::io::Error::from_raw_os_error(2);
        assert!(matches!(
            start_problem(&missing, Problem::App),
            Problem::App(_)
        ));
    }

    #[test]
    fn the_most_useful_problem_is_reported() {
        let own = || Problem::OwnCopy("own".into());
        let shared = || Problem::Unusable("shared".into());
        let blocked = |name: &str| Problem::Blocked(name.into());
        let said = |problem: Problem| problem.detail().unwrap().to_owned();
        assert_eq!(said(worse(Problem::Missing, shared())), "shared");
        assert_eq!(said(worse(own(), shared())), "own");
        assert_eq!(said(worse(own(), blocked("first"))), "first");
        assert_eq!(said(worse(blocked("first"), blocked("second"))), "first");
        assert_eq!(said(worse(blocked("first"), shared())), "first");
    }

    #[test]
    fn an_app_that_dies_while_starting_is_reported() {
        let moment = Duration::from_secs(5);
        assert!(matches!(
            survives(&mut cmd("exit 3"), moment),
            Err(Problem::App(_))
        ));
        survives(&mut cmd("exit 0"), moment).unwrap();
        let mut running = cmd("ping -n 20 127.0.0.1 >nul");
        survives(&mut running, Duration::from_millis(200)).unwrap();
        running.kill().unwrap();
        running.wait().unwrap();
    }

    #[test]
    fn clarity_looks_in_its_own_folder_before_shared_ones() {
        let own = PathBuf::from(r"C:\own");
        let paths = places(vec![own.clone()]);
        let at = |path: &Path| paths.iter().position(|p| p == path);
        let shared =
            PathBuf::from(env::var_os("ProgramFiles").unwrap()).join(r"gstreamer\1.0\msvc_x86_64");
        assert!(at(&own).unwrap() <= 1);
        assert!(at(&own) < at(&shared));
    }
}
