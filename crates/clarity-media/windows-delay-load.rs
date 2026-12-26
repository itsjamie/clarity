// Included by the build scripts of Clarity's programs.

/// Loads GStreamer on first use instead of before `main`. A packaged app would not
/// find it otherwise: see `clarity_media::use_runtime`.
fn load_gstreamer_on_first_use() {
    let target = |name| std::env::var(name).unwrap_or_default();
    if target("CARGO_CFG_TARGET_OS") != "windows" || target("CARGO_CFG_TARGET_ENV") != "msvc" {
        return;
    }
    for library in ["gio-2.0", "glib-2.0", "gobject-2.0", "gstreamer-1.0", "gstsdp-1.0", "gstwebrtc-1.0"] {
        println!("cargo:rustc-link-arg-bins=/DELAYLOAD:{library}-0.dll");
    }
    println!("cargo:rustc-link-arg-bins=delayimp.lib");
}
