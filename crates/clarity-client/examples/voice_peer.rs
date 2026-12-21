//! Synthetic loopback peer for the Chromium voice lab.
#[path = "support/voice_lab.rs"]
mod voice_lab;

#[tokio::main]
async fn main() {
    tracing_subscriber::fmt()
        .with_max_level(tracing::Level::DEBUG)
        .with_target(true)
        .with_env_filter("off,clarity_client::voice=debug")
        .with_writer(std::io::stderr)
        .init();
    voice_lab::run(async || panic!("the synthetic peer cannot capture a window")).await;
}
