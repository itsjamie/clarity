//! Loopback receiver for web/tests/native.spec.ts. Keep invite secrets off
//! the command line and consume decoded frames without opening a window.
//!
//! It leaves after the first moving picture with sound. With
//! `CLARITY_TEST_NATIVE_ROTATION` or `CLARITY_TEST_NATIVE_STAYS` it goes on
//! and says so for each. The second one also says how the room ended.
use anyhow::{Result, ensure};
use clarity_client::invite::parse_invitation;
use clarity_client::viewer::{ViewerCommand, ViewerSession, ViewerSessionConfig, ViewerUpdate};
use clarity_media::FrameSink;
use tokio::sync::mpsc;
use tokio::time::{Duration, interval, timeout};

#[tokio::main]
async fn main() -> Result<()> {
    ensure!(std::env::var_os("CLARITY_MEDIA_HEADLESS").is_some());
    let asked = |name| std::env::var(name).as_deref() == Ok("1");
    let rotate = asked("CLARITY_TEST_NATIVE_ROTATION");
    let stays = asked("CLARITY_TEST_NATIVE_STAYS");
    let mut invite = String::new();
    std::io::stdin().read_line(&mut invite)?;
    let frames = FrameSink::default();
    let (updates, mut events) = mpsc::unbounded_channel();
    let (commands, receiver) = mpsc::unbounded_channel();
    let viewer = ViewerSession::start(
        ViewerSessionConfig {
            invitation: parse_invitation(invite.trim())?,
            display_name: Some("Native viewer".into()),
            identity: None,
            force_relay: rotate,
            frames: Some(frames.clone()),
            native: None,
        },
        updates,
        receiver,
    );
    let mut run = std::pin::pin!(viewer.run());
    let mut tick = interval(Duration::from_millis(200));
    let mut audio_buffers = 0_u64;
    let mut reported_buffers = 0_u64;
    let mut previous: Option<clarity_media::VideoFrame> = None;
    timeout(Duration::from_secs(if rotate || stays { 90 } else { 30 }), async {
        loop {
            tokio::select! {
                result = &mut run => {
                    ensure!(stays, "viewer stopped before decoding motion: {:?}", result?);
                    println!("the session ended: {result:?}");
                    return Ok(());
                }
                Some(event) = events.recv() => {
                    if let ViewerUpdate::Stats(stats) = event
                        && let Some(count) = stats.audio.decoded_buffers
                    {
                        if count < audio_buffers {
                            reported_buffers = 0;
                        }
                        audio_buffers = count;
                    }
                }
                _ = tick.tick() => {
                    let Some(frame) = frames.take() else {continue};
                    ensure!(frame.width > 0 && frame.height > 0);
                    ensure!(frame.data.len() == frame.width as usize * frame.height as usize * 4);
                    if audio_buffers.saturating_sub(reported_buffers) >= 10 && previous.as_ref().is_some_and(|last|
                        last.width == frame.width && last.height == frame.height &&
                        last.data.iter().zip(frame.data.iter()).filter(|(a,b)| a.abs_diff(**b)>32).take(1000).count() == 1000
                    ) {
                        println!("decoded motion and audio {}x{}", frame.width, frame.height);
                        reported_buffers = audio_buffers;
                        if !rotate && !stays { break; }
                    }
                    previous=Some(frame);
                }
            }
        }
        commands.send(ViewerCommand::Leave)?;
        run.await?;
        Ok::<(), anyhow::Error>(())
    }).await?
}
