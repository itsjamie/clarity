//! A second look at the parts of GStreamer. It has a test binary of its own,
//! because nothing else may use GStreamer meanwhile.

#![forbid(unsafe_code)]

#[path = "../../test-support/headless.rs"]
mod headless;

use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use clarity_media::{
    VideoCodecId, call_sharing_gap, ensure_gstreamer, look_for_plugins, video_codec_inventory,
};
use gstreamer::{self as gst, prelude::*};

/// What the child installs while it runs: the plugin for VP8, and the one for screens. Not every
/// computer has that.
const PLUGINS: &str = "CLARITY_TEST_PLUGINS";
/// Where the child has its plugins.
const FOLDER: &str = "GST_PLUGIN_SYSTEM_PATH_1_0";
const SCREEN: &str = match cfg!(windows) {
    true => "d3d11screencapturesrc",
    false => "pipewiresrc",
};

fn encodes_vp8() -> bool {
    let mut inventory = video_codec_inventory().into_iter();
    inventory.any(|entry| entry.codec == VideoCodecId::Vp8 && entry.available)
}

/// Always from the same time, so that no file looks newer than another.
fn write(path: &Path, bytes: &[u8]) {
    fs::write(path, bytes).unwrap();
    let file = File::options().write(true).open(path).unwrap();
    file.set_modified(SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000_000))
        .unwrap();
}

/// Such as an encoder whose driver was installed after Clarity had started.
#[test]
fn a_plugin_that_works_by_now_is_found_without_a_restart() {
    if let (Some(plugins), Some(folder)) = (std::env::var_os(PLUGINS), std::env::var_os(FOLDER)) {
        ensure_gstreamer().unwrap();
        assert!(!encodes_vp8());
        assert!(call_sharing_gap().is_some());
        for plugin in std::env::split_paths(&plugins) {
            let copy = Path::new(&folder).join(plugin.file_name().unwrap());
            write(&copy, &fs::read(plugin).unwrap());
        }
        // GStreamer alone passes by a file that looks the same.
        gst::Registry::update().unwrap();
        assert!(!encodes_vp8());
        look_for_plugins().unwrap();
        assert!(encodes_vp8());
        let screens = std::env::split_paths(&plugins).count() == 2;
        assert_eq!(call_sharing_gap().is_none(), screens);
        gst::ElementFactory::make("vp8enc").build().unwrap();
        // What is in use stays, and so does what comes from no file.
        look_for_plugins().unwrap();
        for element in ["vp8enc", "claritygccbwe"] {
            gst::ElementFactory::make(element).build().unwrap();
        }
        return;
    }
    ensure_gstreamer().unwrap();
    let file = |name| -> PathBuf {
        let plugin = gst::Registry::get().find_plugin(name);
        plugin.and_then(|p| p.filename()).expect("installed")
    };
    // The child has only these, and one that does not load, because its entry
    // point goes by another name.
    let folder = std::env::temp_dir().join(format!("clarity-plugins-{}", std::process::id()));
    fs::create_dir_all(&folder).unwrap();
    let copy = |name| folder.join(file(name).file_name().unwrap());
    for name in ["coreelements", "rtp"] {
        fs::copy(file(name), copy(name)).unwrap();
    }
    let mut broken = fs::read(file("vpx")).unwrap();
    let entry = b"gst_plugin_vpx_get_desc";
    let places: Vec<_> = (0..broken.len() - entry.len())
        .filter(|at| broken[*at..].starts_with(entry))
        .collect();
    assert!(!places.is_empty());
    for at in places {
        broken[at] = b'G';
    }
    write(&copy("vpx"), &broken);
    let screen = gst::ElementFactory::find(SCREEN).and_then(|source| source.plugin());
    let screen = screen.map(|plugin| plugin.filename().expect("installed"));
    let plugins = std::env::join_paths([file("vpx")].into_iter().chain(screen)).unwrap();
    let text = |path: PathBuf| path.to_str().expect("a plain path").to_owned();
    let ran = headless::ran_in_child(
        "a_plugin_that_works_by_now_is_found_without_a_restart",
        &[
            (PLUGINS, plugins.to_str().expect("plain paths")),
            (FOLDER, &text(folder.clone())),
            ("GST_PLUGIN_PATH_1_0", ""),
            ("GST_REGISTRY_1_0", &text(folder.join("registry.bin"))),
        ],
    );
    fs::remove_dir_all(&folder).unwrap();
    assert!(ran);
}
