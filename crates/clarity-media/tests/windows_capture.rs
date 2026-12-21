//! Windows capture end to end: a real display or window captured through
//! Windows Graphics Capture with WASAPI loopback audio, encoded, sent over an
//! in-process WebRTC connection, and decoded. Windows only, and it needs an
//! interactive desktop session with at least one display.
#![cfg(windows)]
#![forbid(unsafe_code)]

use std::io::{BufRead, BufReader};
use std::os::windows::process::CommandExt;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use clarity_media::{
    AudioCapture, AudioSampleSink, Broadcast, BroadcastConfig, BroadcastEvent, CaptureRequest,
    CaptureSource, CaptureStream, CaptureTarget, EncoderSettings, FrameSink, Playback,
    PlaybackConfig, PlaybackEvent, SourceConfig, VideoCodecId, VideoFrame, capture_sources,
};
use clarity_protocol::IceConfiguration;

const VIEWER: &str = "viewer-1";
/// The capture ceiling the tests broadcast at; any real display is larger.
const CEILING: (u32, u32) = (1280, 720);

fn empty_ice() -> IceConfiguration {
    IceConfiguration {
        expires_at: "2026-01-01T00:00:00Z".into(),
        ice_servers: vec![],
    }
}

/// The picker's first display — the primary one — streams to a viewer as
/// real frames, scaled to the capture ceiling, with system audio alongside.
#[tokio::test]
async fn the_primary_display_streams_with_system_audio() {
    let display = capture_sources()
        .into_iter()
        .find(|source| matches!(source.target, CaptureTarget::Display(_)))
        .expect("the desktop has a display");

    let frame = stream_one_frame(&display, None).await;

    // A display larger than the ceiling is scaled to fit it exactly along
    // one axis, aspect preserved.
    assert!(
        frame.width <= CEILING.0 && frame.height <= CEILING.1,
        "{}x{} exceeds the ceiling",
        frame.width,
        frame.height
    );
    assert!(
        frame.width == CEILING.0 || frame.height == CEILING.1,
        "{}x{} was not fitted to the ceiling ({})",
        frame.width,
        frame.height,
        display.detail
    );
}

/// A dedicated window streams real frames and closing it invalidates the pick.
#[tokio::test]
async fn a_window_streams_through_window_capture() {
    let mut fixture = WindowFixture::open();
    let window = capture_sources()
        .into_iter()
        .find(|source| source.target == fixture.1)
        .expect("the test window is listed in the picker");
    let frame = stream_one_frame(&window, Some(&mut fixture)).await;

    assert!(
        frame.width >= 2 && frame.height >= 2,
        "{}x{} from {:?}",
        frame.width,
        frame.height,
        window.name
    );
}

/// Captures `source` with system audio, connects one in-process viewer, and
/// returns the first decoded frame once both video and audio have arrived.
async fn stream_one_frame(
    source: &CaptureSource,
    fixture: Option<&mut WindowFixture>,
) -> VideoFrame {
    let capture = CaptureStream::open(CaptureRequest {
        show_cursor: true,
        target: Some(source.target),
        ..Default::default()
    })
    .await
    .expect("the source opens for capture");

    let (mut broadcast, mut broadcast_events) = Broadcast::start(BroadcastConfig {
        source: SourceConfig::Screen(capture),
        audio: AudioCapture::SystemMix,
        video_codecs: vec![VideoCodecId::Vp8],
        frame_rate: 30,
        ice: empty_ice(),
        force_relay: false,
        preview_frames: None,
        capture_ceiling: Some(CEILING),
    })
    .expect("a real capture broadcast starts");
    assert!(
        broadcast.has_audio(),
        "system audio negotiates an audio leg"
    );
    broadcast
        .add_viewer(
            VIEWER,
            EncoderSettings {
                bitrate_kbps: 4_000,
                adaptive: false,
            },
        )
        .expect("viewer branch builds");

    let frames: FrameSink = Arc::new(Mutex::new(None));
    let samples: AudioSampleSink = Arc::new(Mutex::new(Vec::new()));
    // Both taps replace the device sinks, so no headless override is needed.
    let (playback, mut playback_events) = Playback::start(PlaybackConfig {
        frames: Some(frames.clone()),
        native: None,
        audio_samples: Some(samples.clone()),
        ice: empty_ice(),
        force_relay: false,
    })
    .expect("playback starts");

    let received = || {
        frames.lock().expect("frame lock").is_some()
            && !samples.lock().expect("sample lock").is_empty()
    };
    let deadline = tokio::time::Instant::now() + Duration::from_secs(30);
    let mut ticker = tokio::time::interval(Duration::from_millis(100));
    while !received() {
        tokio::select! {
            _ = tokio::time::sleep_until(deadline) => panic!(
                "media from {:?} did not arrive (video: {}, audio samples: {})",
                source.name,
                frames.lock().expect("frame lock").is_some(),
                samples.lock().expect("sample lock").len(),
            ),
            _ = ticker.tick() => {}
            event = broadcast_events.recv() => match event.expect("broadcast stays alive") {
                BroadcastEvent::Offer { peer_id, sdp, .. } if peer_id == VIEWER => {
                    playback.accept_offer(&sdp).expect("offer applies");
                }
                BroadcastEvent::IceCandidate { peer_id, candidate, sdp_m_line_index }
                    if peer_id == VIEWER =>
                {
                    playback.add_remote_candidate(sdp_m_line_index, &candidate);
                }
                BroadcastEvent::Ended { reason } => panic!("broadcast ended: {reason}"),
                _ => {}
            },
            event = playback_events.recv() => match event.expect("playback stays alive") {
                PlaybackEvent::Answer { sdp } => {
                    broadcast.accept_answer(VIEWER, &sdp).expect("answer applies");
                }
                PlaybackEvent::IceCandidate { candidate, sdp_m_line_index } => {
                    broadcast.add_remote_candidate(VIEWER, sdp_m_line_index, &candidate);
                }
                PlaybackEvent::Ended { reason } => panic!("playback ended: {reason}"),
                _ => {}
            },
        }
    }

    let frame = frames
        .lock()
        .expect("frame lock")
        .clone()
        .expect("a frame arrived");
    if let Some(fixture) = fixture {
        fixture.close();
        let request = CaptureRequest {
            target: Some(source.target),
            ..Default::default()
        };
        assert!(
            CaptureStream::open(request).await.is_err(),
            "a closed window cannot be shared again"
        );
        let lost = tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                match broadcast_events.recv().await.expect("event channel open") {
                    BroadcastEvent::CaptureLost { source_id, .. } => break source_id,
                    BroadcastEvent::Ended { reason } => {
                        panic!("capture loss ended the room: {reason}")
                    }
                    _ => {}
                }
            }
        })
        .await
        .expect("the presenter is told that the window closed");
        assert!(broadcast.idle_if_source(&lost).expect("park lost source"));
        let next = WindowFixture::open();
        let capture = CaptureStream::open(CaptureRequest {
            target: Some(next.1),
            ..Default::default()
        })
        .await
        .expect("open replacement window");
        broadcast
            .replace_source(SourceConfig::Screen(capture))
            .expect("replace lost capture");
        assert!(!broadcast.idle_if_source(&lost).expect("stale loss ignored"));
    }
    drop(playback);
    drop(broadcast);
    assert!(
        clarity_media::drain_teardowns(Duration::from_secs(30)),
        "media teardown completed before process exit"
    );
    frame
}

/// A separate process owns and pumps this HWND so tests never close a user's window.
struct WindowFixture(Child, CaptureTarget);

impl WindowFixture {
    fn open() -> Self {
        let child = Command::new("powershell.exe")
            .args(["-NoProfile", "-NonInteractive", "-Command", r#"
                Add-Type -AssemblyName System.Windows.Forms
                $form = New-Object Windows.Forms.Form
                $form.Text = 'Clarity capture fixture'
                $label = New-Object Windows.Forms.Label
                $label.Dock = 'Fill'
                $form.Controls.Add($label)
                $timer = New-Object Windows.Forms.Timer
                $timer.Interval = 100
                $timer.Add_Tick({ $label.Text = [DateTime]::UtcNow.ToString('HH:mm:ss.fff') })
                $timer.Start()
                $form.Add_Shown({ [Console]::WriteLine($form.Handle.ToInt64()); [Console]::Out.Flush() })
                [Windows.Forms.Application]::Run($form)
            "#])
            .creation_flags(0x08000000) // CREATE_NO_WINDOW hides the shell, not the fixture.
            .stdout(Stdio::piped()).spawn().expect("start test window");
        let mut fixture = Self(child, CaptureTarget::Window(0));
        let mut handle = String::new();
        BufReader::new(fixture.0.stdout.take().unwrap())
            .read_line(&mut handle)
            .unwrap();
        fixture.1 = CaptureTarget::Window(handle.trim().parse().expect("test window handle"));
        fixture
    }

    fn close(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

impl Drop for WindowFixture {
    fn drop(&mut self) {
        self.close();
    }
}
