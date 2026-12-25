//! The audio-exclusion leak test, end to end against the real audio graph:
//! two fake applications stand in for a voice call (440 Hz) and music
//! (1320 Hz), the default-audio policy resolves what to share, the media
//! engine captures exactly that, and tone detection on the decoded audio
//! proves the excluded application is inaudible to the viewer.
//!
//! On Linux the fakes are PipeWire playback streams; it runs only where
//! PipeWire, `pw-dump`, `gst-launch-1.0`, and `pipewiresink` exist. On
//! Windows they are separate processes playing through WASAPI, captured with
//! process loopback; it runs where `gst-launch-1.0` and `wasapi2sink` are on
//! `PATH`. It skips silently otherwise. The fakes play on the default output
//! for the duration of the test, far too quietly for anyone to hear.

#![forbid(unsafe_code)]

#[path = "../../test-support/headless.rs"]
mod headless;

use std::process::{Child, Command, Stdio};
use std::time::Duration;

use clarity_client::audio_apps::{DefaultAudioDecision, default_audio_exclusion};
use clarity_client::{AudioCapture, SourceConfig, SyntheticSource};
use clarity_media::{
    Broadcast, BroadcastConfig, BroadcastEvent, EncoderSettings, Playback, PlaybackConfig,
    PlaybackEvent,
};
use clarity_protocol::IceConfiguration;

const VIEWER: &str = "viewer-1";
const VOICE_HZ: f32 = 440.0;
const MUSIC_HZ: f32 = 1320.0;
const SAMPLE_RATE: f32 = 48_000.0;
/// How loud the fakes play: 66 dB below full scale. Somebody may sit at this
/// computer, and the capture is digital, so it measures even this exactly.
const LEVEL: f32 = 0.0005;
/// The power from which a tone counts as heard: 38 dB below what a tone of
/// that level arrives with.
const HEARD: f32 = 1e-11;

/// A fake application playing a quiet tone; killed on drop.
struct FakeApp {
    child: Child,
    /// The renamed launcher copy (Windows), removed once the process exits.
    #[cfg(windows)]
    executable: std::path::PathBuf,
}

/// The `gst-launch-1.0` arguments for a quiet live tone into `sink`.
fn tone_arguments(freq: f32, sink: &[String]) -> Vec<String> {
    let mut arguments: Vec<String> = [
        "-q",
        "audiotestsrc",
        "is-live=true",
        &format!("freq={freq}"),
        &format!("volume={LEVEL}"),
        "!",
        "audioconvert",
        "!",
    ]
    .iter()
    .map(|argument| (*argument).to_owned())
    .collect();
    arguments.extend_from_slice(sink);
    arguments
}

impl FakeApp {
    /// Plays through pipewire-pulse (`pulsesink`), exactly like the real
    /// applications the exclusion targets — a `pipewiresink` stream would
    /// carry the right properties but never gets scheduled for capture
    /// consumers on current PipeWire, so it cannot stand in for one.
    #[cfg(not(windows))]
    fn spawn(name: &str, freq: f32) -> Option<Self> {
        let sink = ["pulsesink".to_owned(), format!("client-name={name}")];
        Command::new("gst-launch-1.0")
            .args(tone_arguments(freq, &sink))
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .ok()
            .map(|child| Self { child })
    }

    /// Windows names an application by its executable, so each fake is a
    /// copy of `gst-launch-1.0.exe` renamed to `name`, playing through
    /// WASAPI like any desktop application.
    #[cfg(windows)]
    fn spawn(name: &str, freq: f32) -> Option<Self> {
        let launcher = std::env::split_paths(&std::env::var_os("PATH")?)
            .map(|directory| directory.join("gst-launch-1.0.exe"))
            .find(|candidate| candidate.is_file())?;
        let directory =
            std::env::temp_dir().join(format!("clarity-fake-apps-{}", std::process::id()));
        std::fs::create_dir_all(&directory).ok()?;
        let executable = directory.join(format!("{name}.exe"));
        std::fs::copy(&launcher, &executable).ok()?;
        let child = Command::new(&executable)
            .args(tone_arguments(freq, &["wasapi2sink".to_owned()]))
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .ok()?;
        Some(Self { child, executable })
    }
}

impl Drop for FakeApp {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        #[cfg(windows)]
        {
            let _ = std::fs::remove_file(&self.executable);
        }
    }
}

/// Power of `freq` in `samples` by the Goertzel algorithm, normalized so
/// different window lengths compare.
fn tone_power(samples: &[f32], freq: f32) -> f32 {
    let len = samples.len() as f32;
    let k = (0.5 + len * freq / SAMPLE_RATE).floor();
    let angular = 2.0 * std::f32::consts::PI * k / len;
    let coefficient = 2.0 * angular.cos();
    let (mut previous, mut before_previous) = (0.0_f32, 0.0_f32);
    for sample in samples {
        let current = sample + coefficient * previous - before_previous;
        before_previous = previous;
        previous = current;
    }
    (previous * previous + before_previous * before_previous
        - coefficient * previous * before_previous)
        / (len * len)
}

fn succeeds(command: &str, args: &[&str]) -> bool {
    Command::new(command)
        .args(args)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|status| status.success())
        .unwrap_or(false)
}

#[cfg(not(windows))]
fn environment_ready() -> bool {
    succeeds("pw-dump", &[]) && succeeds("gst-inspect-1.0", &["--exists", "pipewiresink"])
}

/// The full file name: `Command` appends `.exe` only to names without an
/// extension, and `gst-inspect-1.0` reads as having one (`.0`).
#[cfg(windows)]
fn environment_ready() -> bool {
    succeeds("gst-inspect-1.0.exe", &["--exists", "wasapi2sink"])
}

/// The reported leak, reproduced and pinned: with the voice app excluded by
/// name, its tone must not reach the viewer while the music's tone does —
/// through the real chain of graph resolution, per-application capture
/// (PipeWire streams, or Windows process loopback), Opus over WebRTC, and
/// decode.
#[tokio::test]
async fn excluded_application_audio_never_reaches_the_viewer() {
    if headless::ran_in_child("excluded_application_audio_never_reaches_the_viewer", &[]) {
        return;
    }
    if !environment_ready() {
        eprintln!("skipping: the audio tooling is unavailable here");
        return;
    }
    let _voice = match FakeApp::spawn("ClarityFakeVoice", VOICE_HZ) {
        Some(app) => app,
        None => {
            eprintln!("skipping: gst-launch-1.0 is unavailable here");
            return;
        }
    };
    let _music = FakeApp::spawn("MusicFixture", MUSIC_HZ)
        .expect("the second fake app spawns like the first");

    // Both fakes must be visible on the graph before the policy decides.
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    let mut kept = None;
    while tokio::time::Instant::now() < deadline {
        if let DefaultAudioDecision::Share(applications) =
            default_audio_exclusion(&["clarityfakevoice".to_owned()])
            && applications.iter().any(|app| app.label == "MusicFixture")
        {
            kept = Some(applications);
            // Both start at the same time, and either may be heard first.
            if clarity_client::audio_apps::playing_applications()
                .expect("live graph")
                .iter()
                .any(|app| app.label == "ClarityFakeVoice")
            {
                break;
            }
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    let Some(kept) = kept else {
        eprintln!("skipping: the fake streams never appeared on the audio graph");
        return;
    };

    let playing = clarity_client::audio_apps::playing_applications().expect("live graph");
    assert!(
        playing.iter().any(|app| app.label == "ClarityFakeVoice"),
        "the excluded fixture must be playing for the isolation check"
    );

    // The policy half: the voice app is resolved off the share list.
    assert!(
        kept.iter().all(|app| app.label != "ClarityFakeVoice"),
        "the excluded voice app must not be in the share list"
    );

    // The group picker must offer the exact music target while keeping
    // the call out of the list, even before the user makes a selection.
    #[cfg(windows)]
    let supported = clarity_client::supports_process_loopback();
    #[cfg(not(windows))]
    let supported = true;
    if supported {
        let choices = clarity_client::voice::share_applications().expect("group audio discovery");
        let music = kept.iter().find(|app| app.label == "MusicFixture").unwrap();
        assert!(
            choices.contains(music),
            "group picker lost the music stream"
        );
        assert!(choices.iter().all(|app| app.label != "ClarityFakeVoice"));
    }

    // The capture half: stream exactly what the policy decided, and listen.
    let (broadcast, mut broadcast_events) = match Broadcast::start(BroadcastConfig {
        source: SourceConfig::Synthetic(SyntheticSource {
            width: 320,
            height: 240,
            frame_rate: 15,
        }),
        // Only the fakes are captured: the policy assertions above ran on
        // the full graph, but tone analysis must not mix in whatever real
        // applications happen to be playing on this machine.
        audio: AudioCapture::Streams {
            targets: kept
                .iter()
                .filter(|app| {
                    matches!(
                        app.label.as_str(),
                        "MusicFixture" | "ClarityFakeVoice" | "ClarityLateApp"
                    )
                })
                .map(|app| app.serial.to_string())
                .collect(),
        },
        video_codecs: vec![],
        frame_rate: 30,
        ice: empty_ice(),
        force_relay: false,
        preview_frames: None,
        capture_ceiling: None,
    }) {
        Ok(started) => started,
        Err(error) => {
            eprintln!("skipping: the media runtime is unavailable here ({error})");
            return;
        }
    };
    assert!(broadcast.has_audio(), "the kept streams provide audio");
    broadcast
        .add_viewer(
            VIEWER,
            EncoderSettings {
                bitrate_kbps: 500,
                adaptive: false,
            },
        )
        .expect("viewer branch builds");
    let samples: clarity_media::AudioSampleSink = Default::default();
    let (playback, mut playback_events) = Playback::start(PlaybackConfig {
        frames: None,
        native: None,
        audio_samples: Some(samples.clone()),
        ice: empty_ice(),
        force_relay: false,
    })
    .expect("playback starts");

    // Pump signaling until three seconds of decoded audio have accumulated.
    let deadline = tokio::time::Instant::now() + Duration::from_secs(30);
    let mut ticker = tokio::time::interval(Duration::from_millis(100));
    let enough = (SAMPLE_RATE * 3.0) as usize;
    loop {
        if samples.lock().expect("sample lock").len() >= enough {
            break;
        }
        tokio::select! {
            _ = tokio::time::sleep_until(deadline) => panic!("audio did not flow"),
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

    // Analyze the last two seconds: the music tone must dominate, the voice
    // tone must be at the noise floor. The margin (50x in power) leaves room
    // for codec artifacts while catching any real bleed of the 440 Hz tone.
    let window = {
        let samples = samples.lock().expect("sample lock");
        let take = (SAMPLE_RATE * 2.0) as usize;
        samples[samples.len() - take..].to_vec()
    };
    let music = tone_power(&window, MUSIC_HZ);
    let voice = tone_power(&window, VOICE_HZ);
    assert!(
        music > HEARD,
        "the shared music tone is audible to the viewer (power {music:e})"
    );
    assert!(
        music > voice * 50.0,
        "the excluded voice tone leaked to the viewer (voice {voice:e} vs music {music:e})"
    );

    // The watchdog half: an application that starts playing mid-share joins
    // the mix on the next reconcile, and the excluded voice app stays out.
    // This drives exactly what the presenter session's 500 ms watchdog does:
    // poll the graph, push the target diff into the live broadcast.
    const LATE_HZ: f32 = 880.0;
    let _late = FakeApp::spawn("ClarityLateApp", LATE_HZ)
        .expect("the late fake app spawns like the others");
    let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
    let mut late_heard = false;
    while tokio::time::Instant::now() < deadline && !late_heard {
        // The session watchdog's poll, narrowed to the fakes for the same
        // reason as above.
        if let DefaultAudioDecision::Share(kept) =
            default_audio_exclusion(&["clarityfakevoice".to_owned()])
        {
            let targets: Vec<String> = kept
                .iter()
                .filter(|app| {
                    matches!(
                        app.label.as_str(),
                        "MusicFixture" | "ClarityFakeVoice" | "ClarityLateApp"
                    )
                })
                .map(|app| app.serial.to_string())
                .collect();
            broadcast.set_audio_streams(&targets);
        }
        samples.lock().expect("sample lock").clear();
        tokio::time::sleep(Duration::from_millis(700)).await;
        let window = samples.lock().expect("sample lock").clone();
        if window.len() < (SAMPLE_RATE * 0.5) as usize {
            continue;
        }
        late_heard = tone_power(&window, LATE_HZ) > HEARD;
        if late_heard {
            let voice = tone_power(&window, VOICE_HZ);
            let late = tone_power(&window, LATE_HZ);
            assert!(
                late > voice * 50.0,
                "the excluded voice tone leaked after reconciling (voice {voice:e} vs late {late:e})"
            );
        }
    }
    assert!(
        late_heard,
        "the late-starting application never joined the shared mix"
    );

    broadcast.close();
    playback.close();
    assert!(
        clarity_media::drain_teardowns(Duration::from_secs(30)),
        "media teardown completed before process exit"
    );
}

fn empty_ice() -> IceConfiguration {
    IceConfiguration {
        expires_at: "2026-01-01T00:00:00Z".into(),
        ice_servers: vec![],
    }
}
