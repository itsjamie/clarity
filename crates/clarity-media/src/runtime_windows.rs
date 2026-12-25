//! Makes GStreamer's libraries loadable, also inside a Windows package.
//!
//! An executable's own imports are resolved before any of its code runs. For a
//! packaged app Windows looks for them only in the package and in System32, never
//! on `PATH`. GStreamer is not in the package, so Clarity's programs load it on
//! first use (see `windows-delay-load.rs`) and say here where it is.
#![allow(unsafe_code)]

use crate::RuntimeProblem;
use gstreamer::{self as gst, prelude::*};
use std::{
    ffi::OsStr,
    io,
    os::windows::ffi::OsStrExt,
    path::{Path, PathBuf},
};
use windows_sys::Win32::System::LibraryLoader::{
    AddDllDirectory, LOAD_LIBRARY_SEARCH_DEFAULT_DIRS, LoadLibraryW, SetDefaultDllDirectories,
    SetDllDirectoryW,
};

/// Set by Clarity's launcher, and by GStreamer's own installer.
const ROOT: &str = "GSTREAMER_1_0_ROOT_MSVC_X86_64";

fn wide(text: &OsStr) -> Vec<u16> {
    text.encode_wide().chain([0]).collect()
}

fn load(library: &OsStr) -> io::Result<()> {
    // SAFETY: a null-terminated name. The library stays loaded for good.
    if unsafe { LoadLibraryW(wide(library).as_ptr()) }.is_null() {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

fn problem(error: &io::Error, text: String) -> RuntimeProblem {
    if error.raw_os_error() == Some(RuntimeProblem::BLOCKED) {
        RuntimeProblem::Blocked(text)
    } else {
        RuntimeProblem::Unusable(text)
    }
}

/// Says where GStreamer is. Call it first thing in `main`: without the library a
/// later call into it ends the process.
pub fn use_runtime() -> Result<(), RuntimeProblem> {
    // SAFETY: null-terminated paths that outlive the calls. Both only change where
    // this process looks for libraries.
    unsafe {
        // Without a known folder Windows searches several, and the current one must
        // not be among them: it can be a download folder.
        SetDllDirectoryW(windows_sys::w!(""));
        if let Some(root) = std::env::var_os(ROOT) {
            let bin = Path::new(&root).join("bin");
            if !AddDllDirectory(wide(bin.as_os_str()).as_ptr()).is_null() {
                SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_DEFAULT_DIRS);
            }
        }
    }
    let library = "gstreamer-1.0-0.dll";
    load(OsStr::new(library)).map_err(|error| {
        problem(
            &error,
            format!(
                "Could not load {library}: {error}. Start Clarity Share with clarity-launcher.exe, or set {ROOT} to a GStreamer installation."
            ),
        )
    })
}

/// What calls, watched screens and voice messages cannot do without: one element from
/// each plugin, and the plugin's file. Capturing a screen, hardware video, voice cleanup
/// and the decoders for files with AV1 or Vorbis are not here, because the app works
/// without them and says what is missing.
const NEEDED: [(&str, &str); 21] = [
    ("queue", "gstcoreelements.dll"),
    ("appsink", "gstapp.dll"),
    ("decodebin", "gstplayback.dll"),
    ("audioconvert", "gstaudioconvert.dll"),
    ("audioresample", "gstaudioresample.dll"),
    ("audiomixer", "gstaudiomixer.dll"),
    // The silence that keeps the sound of a call going.
    ("audiotestsrc", "gstaudiotestsrc.dll"),
    ("volume", "gstvolume.dll"),
    // Voice messages at another speed.
    ("scaletempo", "gstaudiofx.dll"),
    ("wasapi2src", "gstwasapi2.dll"),
    ("opusenc", "gstopus.dll"),
    ("videoconvert", "gstvideoconvertscale.dll"),
    ("videorate", "gstvideorate.dll"),
    ("vp9enc", "gstvpx.dll"),
    ("rtpopuspay", "gstrtp.dll"),
    ("rtpav1pay", "gstrsrtp.dll"),
    ("rtpbin", "gstrtpmanager.dll"),
    ("webrtcbin", "gstwebrtc.dll"),
    ("nicesrc", "gstnice.dll"),
    ("dtlssrtpenc", "gstdtls.dll"),
    ("srtpenc", "gstsrtp.dll"),
];

/// Checks the runtime before the desktop starts, by loading what it needs. Being
/// listed is not enough: GStreamer's list can be older than a policy or a damaged file.
pub fn check_desktop_runtime() -> Result<(), RuntimeProblem> {
    let (major, minor, ..) = gst::version();
    if major != 1 || minor < 28 {
        return Err(RuntimeProblem::Unusable(format!(
            "Expected GStreamer 1.28 or newer, found {major}.{minor}"
        )));
    }
    crate::ensure_gstreamer().map_err(|e| RuntimeProblem::Unusable(e.to_string()))?;
    let plugins = plugins();
    for (element, file) in NEEDED {
        if gst::ElementFactory::find(element).is_none_or(|factory| factory.load().is_err()) {
            return Err(missing(element, plugins.as_deref(), file));
        }
    }
    Ok(())
}

/// Whether a policy is the reason why this element of a plugin's file does not load.
pub(crate) fn is_blocked(element: &str, file: &str) -> bool {
    let problem = missing(element, plugins().as_deref(), file);
    matches!(problem, RuntimeProblem::Blocked(_))
}

/// The folder of GStreamer's plugins.
fn plugins() -> Option<PathBuf> {
    std::env::var_os("GST_PLUGIN_SYSTEM_PATH_1_0")
        .map(PathBuf::from)
        .or_else(|| Some(PathBuf::from(std::env::var_os(ROOT)?).join(r"lib\gstreamer-1.0")))
}

/// GStreamer only says that an element is missing. Loading its file says why.
fn missing(element: &str, plugins: Option<&Path>, file: &str) -> RuntimeProblem {
    let Some(path) = plugins.map(|folder| folder.join(file)) else {
        return RuntimeProblem::Unusable(format!("Missing GStreamer element {element}"));
    };
    match load(path.as_os_str()) {
        Ok(()) => RuntimeProblem::Unusable(format!("GStreamer could not use {file}")),
        Err(error) => problem(&error, format!("Could not load {file}: {error}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_runtime_of_this_machine_passes_the_check() {
        use_runtime().unwrap();
        check_desktop_runtime().unwrap();
    }

    #[test]
    fn a_policy_block_has_its_own_exit_code() {
        let code = |error| problem(&io::Error::from_raw_os_error(error), String::new()).exit_code();
        assert_eq!(code(4551), 4551, "ERROR_SYSTEM_INTEGRITY_POLICY_VIOLATION");
        assert_eq!(code(126), 1, "ERROR_MOD_NOT_FOUND");
    }

    #[test]
    fn a_missing_element_names_the_file_and_the_reason() {
        let nowhere = missing("vp9enc", Some(Path::new(r"C:\nowhere")), "gstvpx.dll");
        assert!(
            matches!(&nowhere, RuntimeProblem::Unusable(text) if text.contains("gstvpx.dll: ")),
            "{nowhere}"
        );
        assert!(
            missing("vp9enc", None, "gstvpx.dll")
                .to_string()
                .contains("vp9enc")
        );
        assert!(!is_blocked("vp9enc", "gstnothing.dll"), "it is not there");
    }
}
