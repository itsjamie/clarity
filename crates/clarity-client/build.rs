include!("../clarity-media/windows-delay-load.rs");

fn main() {
    println!("cargo:rerun-if-changed=../clarity-media/windows-delay-load.rs");
    load_gstreamer_on_first_use();
}
