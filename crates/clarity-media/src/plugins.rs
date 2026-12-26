//! A second look at the parts of GStreamer that this computer has.

use std::sync::RwLock;
use std::time::Duration;

use gstreamer as gst;

use crate::playback::{PlaybackError, ensure_gstreamer};

/// Held while the list of plugins changes.
static LIST: RwLock<()> = RwLock::new(());

/// Waits until the list of plugins stands still.
pub(crate) fn settled() {
    drop(LIST.read());
}

/// Finds what was installed, repaired or removed since the start, such as the
/// driver of a graphics card. It takes a second or more: not for the UI thread.
///
/// Call it only while nothing shares, watches or talks, because a pipeline could
/// miss a part meanwhile. One that starts meanwhile waits in [`ensure_gstreamer`].
pub fn look_for_plugins() -> Result<(), PlaybackError> {
    ensure_gstreamer()?;
    let failed = |why: String| PlaybackError::Init(why);
    // What just ended is still taken apart in the background.
    if !crate::drain_teardowns(Duration::from_secs(5)) {
        return Err(failed("a pipeline is still closing".into()));
    }
    let _changes = LIST.write();
    let registry = gst::Registry::get();
    for plugin in registry.plugins().iter().filter(|plugin| outdated(plugin)) {
        registry.remove_plugin(plugin);
    }
    gst::Registry::update().map_err(|error| failed(error.to_string()))
}

/// Whether this plugin has to be forgotten to be looked at again. An update
/// passes by every file that is listed already, also one that has changed. So it
/// would miss a plugin that did not load at first, and the encoders of NVIDIA,
/// which are listed only while their driver is there. One in use stays, because
/// nothing can be loaded twice.
fn outdated(plugin: &gst::Plugin) -> bool {
    let flags = plugin.plugin_flags();
    let failed = flags.contains(gst::PluginFlags::BLACKLISTED);
    !plugin.is_loaded() && (failed || plugin.plugin_name() == "nvcodec")
}
