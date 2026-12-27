//! The running binary selects the installation. A tag, link or command line
//! can never choose a different channel, publisher, directory or launcher.
mod signature;
mod version;

use super::{Build, Channel, Prepared, Problem, SetupInfo, Version};
use std::{
    ffi::{OsStr, OsString},
    fs::File,
    io::Seek,
    os::windows::{
        ffi::{OsStrExt, OsStringExt},
        fs::OpenOptionsExt,
        process::CommandExt,
    },
    path::{Path, PathBuf},
    process::{Command, Stdio},
};
use windows_registry::CURRENT_USER;
use windows_sys::Win32::{
    Storage::FileSystem::FILE_SHARE_READ,
    System::{SystemInformation::GetSystemDirectoryW, Threading::CREATE_NO_WINDOW},
    UI::WindowsAndMessaging::{MB_ICONERROR, MB_OK, MessageBoxW},
};

fn wide(value: impl AsRef<OsStr>) -> Vec<u16> {
    value.as_ref().encode_wide().chain([0]).collect()
}

fn bin(channel: Channel) -> Option<PathBuf> {
    let key = format!(r"Software\ClarityShare\Installations\{}", channel.id());
    let path = PathBuf::from(CURRENT_USER.open(key).ok()?.get_string("Bin").ok()?);
    path.is_absolute().then_some(path)
}

/// Inno Setup has separate per-user keys for stable, development and unsigned
/// builds. Only the first two are eligible, and only from their own bin.
pub(super) fn source() -> Option<Build> {
    let exe = std::env::current_exe().ok()?.canonicalize().ok()?;
    let channel = super::installed_channel(&exe, |id| bin(id)?.canonicalize().ok())?;
    let key = format!(
        r"Software\Microsoft\Windows\CurrentVersion\Uninstall\{}_is1",
        channel.id()
    );
    let text = CURRENT_USER
        .open(key)
        .ok()?
        .get_string("DisplayVersion")
        .ok()?;
    Some(Build {
        channel,
        version: Version::parse(&text)?,
    })
}

fn locked(path: &Path) -> Result<File, Problem> {
    File::options()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .open(path)
        .map_err(|_| Problem::Disk)
}

/// Recheck on the worker before both the network request and the download.
/// The existing signed GUI is the pin, never a certificate from the release.
pub(super) fn installed_signer(installed: Build) -> Result<[u8; 32], Problem> {
    if source() != Some(installed) {
        return Err(Problem::Identity);
    }
    let dir = bin(installed.channel).ok_or(Problem::Identity)?;
    bin_signer(&dir, installed.channel)
}

fn bin_signer(dir: &Path, channel: Channel) -> Result<[u8; 32], Problem> {
    let signer = |name: &str| {
        let path = dir.join(name);
        signature::signer(&path, &locked(&path)?, channel)
    };
    let expected = signer("clarity-gui.exe")?;
    if signer("clarity-launcher.exe")? != expected || signer("clarity.exe")? != expected {
        return Err(Problem::Identity);
    }
    Ok(expected)
}

pub(super) fn verify(setup: &Prepared, expected: &[u8; 32]) -> Result<(), Problem> {
    let path: &Path = &setup.file;
    let mut file = locked(path)?;
    setup.package.verify(&mut file)?;
    file.rewind().map_err(|_| Problem::Disk)?;
    let signer = signature::signer(path, &file, setup.installed.channel)?;
    let info = version::read(path, signer)?;
    if !setup.matches(&info, expected) {
        return Err(Problem::Identity);
    }
    Ok(())
}

fn system_directory() -> Option<PathBuf> {
    let mut buffer = [0u16; 32768];
    // SAFETY: The buffer holds the advertised number of WCHARs.
    let len = unsafe { GetSystemDirectoryW(buffer.as_mut_ptr(), buffer.len() as u32) } as usize;
    (0 < len && len < buffer.len()).then(|| OsString::from_wide(&buffer[..len]).into())
}

fn powershell() -> Option<Command> {
    let system = system_directory()?;
    let mut command = Command::new(system.join(r"WindowsPowerShell\v1.0\powershell.exe"));
    command
        .creation_flags(CREATE_NO_WINDOW)
        // An inherited PowerShell 7 module path can hide Windows PowerShell's
        // Get-FileHash. Use the system modules that ship with this executable.
        .env(
            "PSModulePath",
            system.join(r"WindowsPowerShell\v1.0\Modules"),
        )
        .current_dir(system)
        .args(["-NoLogo", "-NoProfile", "-NonInteractive", "-Command"]);
    Some(command)
}

fn start_helper(setup: &Prepared) -> Option<()> {
    if source() != Some(setup.installed) {
        return None;
    }
    let bin = bin(setup.installed.channel)?;
    let root = bin.canonicalize().ok()?;
    if setup.file.canonicalize().ok()?.starts_with(root.parent()?) {
        return None;
    }
    // A fixed, embedded command. Nothing from the network, registry or
    // filesystem is interpolated into PowerShell source or evaluated as code.
    powershell()?
        .arg(concat!(
            include_str!("windows/install.ps1"),
            "\nStart-ClarityUpdate"
        ))
        .env("CLARITY_UPDATE_PARENT", std::process::id().to_string())
        .env("CLARITY_UPDATE_ID", setup.installed.channel.id())
        .env("CLARITY_UPDATE_BIN", bin)
        .env("CLARITY_UPDATE_FROM", setup.installed.version.to_string())
        .env("CLARITY_UPDATE_TO", setup.package.build.version.to_string())
        .env("CLARITY_UPDATE_FILE", setup.file.as_os_str())
        .env("CLARITY_UPDATE_SHA256", &setup.package.digest)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    Some(())
}

/// Called by main only after a confirmed restart and a clean window exit.
pub fn install(mut setup: Prepared) {
    if start_helper(&setup).is_some() {
        // The helper now owns cleanup, including on Setup failure.
        setup.file.disable_cleanup(true);
    } else {
        let message =
            wide("Couldn't start the update. Reopen Clarity Share and check for updates again.");
        // SAFETY: No parent window remains. Both strings are terminated.
        unsafe {
            MessageBoxW(
                std::ptr::null_mut(),
                message.as_ptr(),
                wide(crate::APP).as_ptr(),
                MB_ICONERROR | MB_OK,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::updates::Package;
    use std::fs;

    #[test]
    fn helper_overrides_inherited_module_paths_with_windows_powershell_modules() {
        let helper = powershell().unwrap();
        let expected = system_directory()
            .unwrap()
            .join(r"WindowsPowerShell\v1.0\Modules");
        let modules = helper
            .get_envs()
            .find(|(name, _)| *name == "PSModulePath")
            .and_then(|(_, value)| value);
        assert_eq!(modules, Some(expected.as_os_str()));
    }

    #[test]
    fn helper_waits_and_only_reopens_the_expected_installation() {
        let output = powershell()
            .unwrap()
            .arg(concat!(
                include_str!("windows/install.ps1"),
                "\n",
                include_str!("../../../../deploy/windows/test-self-update.ps1")
            ))
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
    }

    #[test]
    fn unsigned_files_are_never_accepted_even_on_the_preview_channel() {
        let file = tempfile::Builder::new()
            .suffix(".exe")
            .tempfile()
            .unwrap()
            .into_temp_path();
        fs::write(&file, b"not signed").unwrap();
        for channel in [Channel::Stable, Channel::Preview] {
            assert!(signature::signer(&file, &locked(&file).unwrap(), channel).is_err());
        }
    }

    /// Exercise a local packaging run with its signed payload, without
    /// installing anything, running Setup or trusting a new certificate.
    #[test]
    #[ignore = "requires CLARITY_TEST_SETUP and CLARITY_TEST_BIN from a signed Inno build"]
    fn signed_setup_matches_the_packaged_binaries() {
        let path = PathBuf::from(std::env::var_os("CLARITY_TEST_SETUP").expect("Setup EXE"));
        let bin = PathBuf::from(std::env::var_os("CLARITY_TEST_BIN").expect("signed bin folder"));
        let version = version::read(&path, [0; 32]).unwrap().version;
        let channel = [Channel::Stable, Channel::Preview]
            .into_iter()
            .find(|&channel| path.ends_with(channel.asset(version)))
            .expect("release asset name");
        let signer = bin_signer(&bin, channel).unwrap();
        let digest = fs::read_to_string(path.with_extension("exe.sha256")).unwrap();
        let file = tempfile::Builder::new()
            .suffix(".exe")
            .tempfile()
            .unwrap()
            .into_temp_path();
        let size = fs::copy(&path, &file).unwrap();
        let mut setup = Prepared {
            installed: Build {
                channel,
                version: Version([0; 4]),
            },
            package: Package {
                build: Build { channel, version },
                size,
                digest: digest
                    .split_whitespace()
                    .next()
                    .unwrap()
                    .to_ascii_lowercase(),
            },
            file,
        };
        verify(&setup, &signer).expect("valid signed update");
        assert_eq!(verify(&setup, &[0; 32]), Err(Problem::Identity));
        setup.installed.version = version;
        assert_eq!(verify(&setup, &signer), Err(Problem::Identity));

        // Changing even one signed byte must invalidate the signature on
        // development builds too, independent of the download digest.
        let mut data = fs::read(&setup.file).unwrap();
        data[0x40] ^= 1;
        fs::write(&setup.file, data).unwrap();
        assert!(signature::signer(&setup.file, &locked(&setup.file).unwrap(), channel).is_err());
    }
}
