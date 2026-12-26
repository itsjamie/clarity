include!("../clarity-media/windows-delay-load.rs");

fn main() {
    println!("cargo:rerun-if-changed=../clarity-media/windows-delay-load.rs");
    load_gstreamer_on_first_use();
    #[cfg(windows)]
    if std::env::var("CARGO_CFG_TARGET_OS").unwrap() == "windows" {
        embed_icon();
    }
}

#[cfg(windows)]
fn embed_icon() {
    use resvg::{
        tiny_skia::{Pixmap, Transform},
        usvg::Tree,
    };
    use std::{env, fs, path::PathBuf};

    println!("cargo:rerun-if-changed=assets/clarity-logo.svg");
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let tree = Tree::from_data(
        include_bytes!("assets/clarity-logo.svg"),
        &Default::default(),
    )
    .unwrap();
    // ICO directory followed by individually rasterized PNGs. Windows uses
    // zero for a 256px dimension in the one-byte directory fields.
    let sizes = [16u32, 20, 24, 32, 40, 48, 64, 96, 128, 256];
    let mut ico = vec![0, 0, 1, 0, sizes.len() as u8, 0];
    let mut images = Vec::new();
    for size in sizes {
        let scale = size as f32 / tree.size().width();
        let mut pixmap = Pixmap::new(size, size).unwrap();
        resvg::render(
            &tree,
            Transform::from_scale(scale, scale),
            &mut pixmap.as_mut(),
        );
        let png = pixmap.encode_png().unwrap();
        let offset = 6 + 16 * sizes.len() + images.len();
        ico.extend([size as u8, size as u8, 0, 0, 1, 0, 32, 0]);
        ico.extend((png.len() as u32).to_le_bytes());
        ico.extend((offset as u32).to_le_bytes());
        images.extend(png);
    }
    ico.extend(images);
    fs::write(out.join("clarity.ico"), ico).unwrap();
    fs::write(out.join("icon.rc"), "1 ICON \"clarity.ico\"\r\n").unwrap();
    let target = env::var("TARGET").unwrap();
    let status = cc::windows_registry::find(&target, "rc.exe")
        .expect("Windows SDK resource compiler")
        .current_dir(&out)
        .args(["/nologo", "icon.rc"])
        .status()
        .unwrap();
    assert!(status.success(), "Could not compile Clarity icon");
    println!(
        "cargo:rustc-link-arg-bin=clarity-gui={}",
        out.join("icon.res").display()
    );
}
