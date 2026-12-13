//! In-memory audio and video sinks keep these real WebRTC calls off the desktop.
//! Drop selected Opus RTP buffers after packetization so sequence gaps reach the receiver.
use super::{
    AudioCapture, Broadcast, BroadcastConfig, BroadcastEvent, EncoderSettings, SourceConfig,
    SyntheticSource, VideoCodecId,
};
use crate::{AudioSampleSink, Playback, PlaybackConfig, PlaybackEvent};
use clarity_protocol::IceConfiguration;
use gstreamer::{self as gst, prelude::*};
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};
use std::time::Duration;
use tokio::sync::mpsc::UnboundedReceiver;

const RATE: usize = 48_000;
const WINDOW: usize = RATE / 10;
const VIEWER: &str = "audio-probe";

#[derive(Debug, Default)]
struct Quality {
    windows: usize,
    weak: usize,
    distorted: usize,
    noisy: usize,
    peak: f32,
    worst_noise: f64,
}

fn phase(i: usize) -> f64 {
    std::f64::consts::TAU * 440.0 * i as f64 / RATE as f64
}

fn analyze(samples: &[f32]) -> Quality {
    let mut quality = Quality::default();
    // Exactly 44 cycles per window. Project onto both quadratures so arbitrary
    // Opus delay and a phase change between windows do not count as noise.
    for block in samples.as_chunks::<WINDOW>().0 {
        quality.windows += 1;
        let mut energy = 0.;
        let mut sin = 0.;
        let mut cos = 0.;
        let mut difference = 0.;
        for (i, &sample) in block.iter().enumerate() {
            assert!(sample.is_finite(), "non-finite PCM");
            quality.peak = quality.peak.max(sample.abs());
            let value = f64::from(sample);
            energy += value * value;
            let (s, c) = phase(i).sin_cos();
            sin += s * value;
            cos += c * value;
            if i > 0 {
                difference += (value - f64::from(block[i - 1])).powi(2);
            }
        }
        let tone = 2. * (sin * sin + cos * cos) / WINDOW as f64;
        let rms = (energy / WINDOW as f64).sqrt();
        // The source has amplitude 0.05. Broadband static has much larger
        // adjacent-sample differences than a sine, even across a phase slip.
        let noise = (difference / WINDOW as f64).sqrt();
        quality.worst_noise = quality.worst_noise.max(noise);
        quality.weak += usize::from(rms < 0.012);
        quality.distorted += usize::from(tone < energy * 0.90);
        quality.noisy += usize::from(noise > 0.012);
    }
    quality
}

#[test]
fn detector_separates_tone_silence_and_static() {
    let tone: Vec<_> = (0..WINDOW).map(|i| 0.05 * phase(i).sin() as f32).collect();
    let clean = analyze(&tone);
    assert_eq!(clean.weak + clean.noisy + clean.distorted, 0);
    assert_eq!(analyze(&vec![0.; WINDOW]).weak, 1);
    let mut seed = 1_u32;
    let noise: Vec<_> = (0..WINDOW)
        .map(|_| {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            (seed as i32 as f32 / i32::MAX as f32) * 0.05
        })
        .collect();
    let bad = analyze(&noise);
    assert_eq!((bad.noisy, bad.distorted), (1, 1));
}

struct Call {
    host: Broadcast,
    outgoing: UnboundedReceiver<BroadcastEvent>,
    viewer: Playback,
    incoming: UnboundedReceiver<PlaybackEvent>,
    samples: AudioSampleSink,
    restarts: usize,
    audio_stats: crate::AudioStats,
}

fn source(width: u32, height: u32) -> SourceConfig {
    SourceConfig::Synthetic(SyntheticSource {
        width,
        height,
        frame_rate: 30,
    })
}

impl Call {
    async fn start() -> Self {
        Self::with_audio(AudioCapture::SystemMix).await
    }

    async fn with_audio(audio: AudioCapture) -> Self {
        Self::configured(audio, true).await
    }
    async fn configured(audio: AudioCapture, adaptive: bool) -> Self {
        let ice = IceConfiguration {
            expires_at: "2099-01-01T00:00:00Z".into(),
            ice_servers: vec![],
        };
        let (host, outgoing) = Broadcast::start(BroadcastConfig {
            source: source(640, 360),
            audio,
            video_codecs: vec![VideoCodecId::Vp8],
            frame_rate: 30,
            ice: ice.clone(),
            force_relay: false,
            preview_frames: None,
            capture_ceiling: None,
        })
        .unwrap();
        assert!(host.has_audio());
        host.add_viewer(
            VIEWER,
            EncoderSettings {
                bitrate_kbps: if adaptive {
                    1500
                } else {
                    super::VIDEO_MIN_KBPS
                },
                adaptive,
            },
        )
        .unwrap();
        let samples = AudioSampleSink::default();
        let frames = crate::FrameSink::default();
        let (viewer, incoming) = Playback::start(PlaybackConfig {
            frames: Some(frames.clone()),
            native: None,
            audio_samples: Some(samples.clone()),
            ice,
            force_relay: false,
        })
        .unwrap();
        let mut call = Self {
            host,
            outgoing,
            viewer,
            incoming,
            samples,
            restarts: 0,
            audio_stats: Default::default(),
        };
        tokio::time::timeout(Duration::from_secs(20), async {
            while call.samples.lock().unwrap().len() < RATE / 2 || frames.lock().unwrap().is_none()
            {
                call.pump(Duration::from_millis(100)).await;
            }
        })
        .await
        .expect("both audio and video must arrive");
        call
    }

    async fn pump(&mut self, duration: Duration) {
        let deadline = tokio::time::Instant::now() + duration;
        loop {
            tokio::select! {
                _ = tokio::time::sleep_until(deadline) => break,
                event = self.outgoing.recv() => match event.expect("broadcast stays alive") {
                    BroadcastEvent::Offer { sdp, ice_restart, .. } => {
                        self.restarts += usize::from(ice_restart);
                        self.viewer.accept_offer(&sdp).unwrap();
                    }
                    BroadcastEvent::IceCandidate { candidate, sdp_m_line_index, .. } => {
                        self.viewer.add_remote_candidate(sdp_m_line_index, &candidate);
                    }
                    BroadcastEvent::Ended { reason } => panic!("broadcast ended: {reason}"),
                    _ => {}
                },
                event = self.incoming.recv() => match event.expect("viewer stays alive") {
                    PlaybackEvent::Answer { sdp } => self.host.accept_answer(VIEWER, &sdp).unwrap(),
                    PlaybackEvent::IceCandidate { candidate, sdp_m_line_index } => {
                        self.host.add_remote_candidate(VIEWER, sdp_m_line_index, &candidate);
                    }
                    PlaybackEvent::Stats(stats) => self.audio_stats = stats.audio,
                    PlaybackEvent::Ended { reason } => panic!("playback ended: {reason}"),
                    _ => {}
                },
            }
        }
    }

    async fn measure(&mut self, label: &str, seconds: usize, impaired: bool) {
        self.samples.lock().unwrap().clear();
        self.pump(Duration::from_secs(seconds as u64)).await;
        let samples = std::mem::take(&mut *self.samples.lock().unwrap());
        let quality = analyze(&samples);
        eprintln!("{label}: {} ms {quality:?}", samples.len() / 48);
        assert!(
            quality.windows >= seconds * if impaired { 7 } else { 9 },
            "missing decoded audio: {label}"
        );
        assert!(
            quality.peak < 0.20 && quality.noisy == 0,
            "static or spikes: {label}"
        );
        if impaired {
            assert!(
                quality.weak * 4 < quality.windows,
                "extended silence: {label}"
            );
        } else {
            assert!(
                quality.weak == 0 && quality.distorted <= 1,
                "tone lost: {label}"
            );
        }
    }

    fn opus_pad(&self) -> gst::Pad {
        let pay = self
            .host
            .pipeline
            .children()
            .into_iter()
            .find(|element| element.factory().is_some_and(|f| f.name() == "rtpopuspay"))
            .unwrap();
        pay.static_pad("src").unwrap()
    }

    fn finish(self) {
        self.viewer.close();
        self.host.close();
    }
}

#[tokio::test]
async fn decoded_opus_stays_clean_during_normal_video() {
    let mut call = Call::start().await;
    call.measure("baseline", 3, false).await;
    call.finish();
}

#[tokio::test]
#[ignore = "extended audio stress test with deliberate RTP loss and renegotiation"]
async fn decoded_opus_survives_loss_and_recovery() {
    let mut call = Call::start().await;
    let pad = call.opus_pad();
    for (period, burst) in [(50, 1), (10, 1), (50, 5), (50, 10)] {
        let count = Arc::new(AtomicUsize::new(0));
        let sent = count.clone();
        let probe = pad
            .add_probe(gst::PadProbeType::BUFFER, move |_, _| {
                if sent.fetch_add(1, Ordering::Relaxed) % period < burst {
                    gst::PadProbeReturn::Drop
                } else {
                    gst::PadProbeReturn::Ok
                }
            })
            .unwrap();
        call.measure(&format!("drop {burst} of {period}"), 5, true)
            .await;
        pad.remove_probe(probe);
        assert!(count.load(Ordering::Relaxed) >= 200);
        call.pump(Duration::from_millis(350)).await;
        call.measure("clean after loss", 3, false).await;
    }
    assert!(call.audio_stats.concealed_samples.is_some_and(|n| n > 0));
    assert!(call.audio_stats.gaps.is_some());
    for round in 1..=3 {
        call.host.restart_ice(VIEWER);
        call.measure("ICE restart", 3, false).await;
        assert_eq!(call.restarts, round);
        call.host.pause();
        call.pump(Duration::from_millis(800)).await;
        call.host.resume();
        call.pump(Duration::from_millis(350)).await;
        call.measure("resume", 2, false).await;
        call.host.idle().unwrap();
        call.pump(Duration::from_millis(700)).await;
        call.host
            .replace_source(source(640 * round as u32, 360 * round as u32))
            .unwrap();
        call.pump(Duration::from_millis(500)).await;
        call.measure("restart capture", 3, false).await;
    }
    call.finish();
}

#[tokio::test]
#[ignore = "two-minute soak with three simultaneous WebRTC calls"]
async fn concurrent_opus_soak() {
    async fn run(index: usize) {
        let mut call = Call::start().await;
        for interval in 0..12 {
            call.host.set_bitrate(
                VIEWER,
                if (interval + index).is_multiple_of(2) {
                    400
                } else {
                    2400
                },
            );
            call.measure(&format!("call {index} interval {interval}"), 10, false)
                .await;
        }
        call.finish();
    }
    tokio::join!(run(1), run(2), run(3));
}

#[tokio::test]
#[ignore = "five-minute monotonic clock and decoded PCM comparison"]
async fn sustained_audio_clock() {
    let mut call = Call::start().await;
    call.samples.lock().unwrap().clear();
    let start = std::time::Instant::now();
    let mut count = 0;
    for interval in 1..=30 {
        call.pump(Duration::from_secs(10)).await;
        // Keep all samples arriving during analysis for the next interval.
        let samples = std::mem::take(&mut *call.samples.lock().unwrap());
        count += samples.len();
        let elapsed = start.elapsed().as_secs_f64();
        let drift = count as f64 / RATE as f64 - elapsed;
        let quality = analyze(&samples);
        eprintln!(
            "interval {interval}: elapsed={elapsed:.3}s cumulative difference={drift:.3}s {quality:?}"
        );
        assert_eq!(quality.noisy + quality.weak, 0);
        assert!(quality.distorted <= 1 && quality.peak < 0.2);
        assert!(
            drift.abs() < 0.5,
            "decoded audio diverged by over half a second"
        );
    }
    call.finish();
}

#[cfg(windows)]
#[tokio::test]
#[ignore = "requires Windows WASAPI process loopback and gst-launch on PATH"]
async fn wasapi_process_mix() {
    use std::os::windows::process::CommandExt;
    use std::process::{Child, Command, Stdio};
    struct Tone(Child);
    impl Drop for Tone {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
    fn launch(frequency: &str) -> Tone {
        Tone(
            Command::new("gst-launch-1.0.exe")
                .creation_flags(0x08000000)
                .args([
                    "-q",
                    "audiotestsrc",
                    "is-live=true",
                    frequency,
                    "volume=0.05",
                    "!",
                    "audioconvert",
                    "!",
                    "wasapi2sink",
                    "mute=true",
                    "continue-on-error=false",
                ])
                .stdout(Stdio::null())
                .spawn()
                .unwrap(),
        )
    }
    let mut first = launch("freq=440");
    let mut second = launch("freq=880");
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert!(first.0.try_wait().unwrap().is_none() && second.0.try_wait().unwrap().is_none());
    let both = [first.0.id().to_string(), second.0.id().to_string()];
    let mut call = Call::with_audio(AudioCapture::Streams {
        targets: both[..1].to_vec(),
    })
    .await;
    eprintln!("WASAPI reading: {:?}", call.host.outgoing_audio());
    // Muting WASAPI also silences process loopback. Verify the real silent path,
    // then stamp the known tones into the live legs just before the mixer.
    // Keep the captured buffer sizes, timestamps, discontinuities and pacing.
    call.samples.lock().unwrap().clear();
    call.pump(Duration::from_secs(2)).await;
    let silence = std::mem::take(&mut *call.samples.lock().unwrap());
    assert!(silence.len() > RATE && analyze(&silence).peak < 0.001);
    stamp(&call.host, &both[0], 1.);
    call.pump(Duration::from_millis(500)).await;
    call.measure("first WASAPI leg", 4, false).await;
    for _ in 0..4 {
        call.host.set_audio_streams(&both);
        stamp(&call.host, &both[1], 2.);
        call.pump(Duration::from_millis(500)).await;
        call.samples.lock().unwrap().clear();
        call.pump(Duration::from_secs(3)).await;
        let mix = std::mem::take(&mut *call.samples.lock().unwrap());
        let quality = analyze(&mix);
        eprintln!("dual WASAPI mix {quality:?}");
        assert!(quality.windows >= 27 && quality.noisy == 0 && quality.peak < 0.2);
        for harmonic in [1., 2.] {
            let present = mix
                .as_chunks::<WINDOW>()
                .0
                .iter()
                .filter(|block| {
                    let (mut sin, mut cos) = (0., 0.);
                    for (i, &value) in block.iter().enumerate() {
                        let (s, c) = (phase(i) * harmonic).sin_cos();
                        sin += f64::from(value) * s;
                        cos += f64::from(value) * c;
                    }
                    2. * sin.hypot(cos) / WINDOW as f64 > 0.02
                })
                .count();
            eprintln!("harmonic {harmonic} present in {present} windows");
            assert!(present >= quality.windows - 2);
        }
        call.host.set_audio_streams(&both[..1]);
        call.pump(Duration::from_millis(500)).await;
        call.measure("one process", 3, false).await;
    }
    call.finish();
}

#[cfg(windows)]
fn stamp(host: &Broadcast, target: &str, harmonic: f64) {
    let audio = host.shared.audio.lock().unwrap();
    let super::AudioHead::Mix(mix) = &audio.head else {
        panic!("no application mixer")
    };
    let pad = mix.legs[target].last().unwrap().static_pad("src").unwrap();
    let position = AtomicUsize::new(0);
    pad.add_probe(gst::PadProbeType::BUFFER, move |_, info| {
        if let Some(buffer) = info.buffer_mut() {
            let buffer = buffer.make_mut();
            buffer.unset_flags(gst::BufferFlags::GAP);
            if let Ok(mut data) = buffer.map_writable() {
                let frames = data.as_mut_slice().as_chunks_mut::<8>().0;
                let start = position.fetch_add(frames.len(), Ordering::Relaxed);
                for (i, frame) in frames.iter_mut().enumerate() {
                    let value = (0.05 * (phase(start + i) * harmonic).sin() as f32).to_le_bytes();
                    frame[..4].copy_from_slice(&value);
                    frame[4..].copy_from_slice(&value);
                }
            }
        }
        gst::PadProbeReturn::Ok
    })
    .unwrap();
}

// Hold one packet out of every ten until the next packet has crossed the
// payloader, then deliver the pair backwards. A late packet stays on the
// original streaming thread, so no worker can outlive this test.
#[tokio::test]
#[ignore = "RTP jitter, reordering, bandwidth cap and encoder stalls"]
async fn audio_transport_disruption() {
    use std::sync::Mutex;
    // Drive the real controller deterministically instead of letting localhost GCC
    // compete with the injected transport estimates.
    let mut call = Call::configured(AudioCapture::SystemMix, false).await;
    let budget_control = call.host.shared.viewers.lock().unwrap()[VIEWER]
        .audio_budget
        .clone()
        .unwrap();
    let pad = call.opus_pad();
    // Opus uses variable bitrate. Set the byte budget from the actual steady
    // stream, so even an inexpensive sine wave exceeds the simulated link.
    let bytes = Arc::new(AtomicUsize::new(0));
    let observed = bytes.clone();
    let baseline = pad
        .add_probe(gst::PadProbeType::BUFFER, move |_, info| {
            observed.fetch_add(info.buffer().unwrap().size(), Ordering::Relaxed);
            gst::PadProbeReturn::Ok
        })
        .unwrap();
    call.pump(Duration::from_secs(3)).await;
    pad.remove_probe(baseline);
    let rate = bytes.load(Ordering::Relaxed) as f64 / 3. * 0.8;
    eprintln!("audio RTP budget {:.1} kbps", rate * 8. / 1000.);
    for mode in [
        "jitter",
        "reordering",
        "encoder stalls",
        "80% bandwidth",
        "64 kbps Opus",
    ] {
        let reduced = mode == "64 kbps Opus";
        if reduced {
            let now = std::time::Instant::now();
            assert_eq!(budget_control.update(now, 600, Some(664000)), 128);
            call.pump(Duration::from_secs(6)).await;
            assert_eq!(
                budget_control.update(std::time::Instant::now(), 600, None),
                64
            );
            assert_eq!(budget_control.encoder.property::<i32>("bitrate"), 64000);
            call.pump(Duration::from_millis(500)).await;
        }
        let counter = Arc::new(AtomicUsize::new(0));
        let affected = counter.clone();
        let index = AtomicUsize::new(0);
        let held = Mutex::new(None);
        let budget = Mutex::new((std::time::Instant::now(), 2800.0_f64));
        let probe = pad
            .add_probe(gst::PadProbeType::BUFFER, move |pad, info| {
                let n = index.fetch_add(1, Ordering::Relaxed);
                match mode {
                    "jitter" if n.is_multiple_of(8) => {
                        let delay = [35, 65, 100, 125][(n / 8) % 4];
                        std::thread::sleep(Duration::from_millis(delay));
                        affected.fetch_add(1, Ordering::Relaxed);
                    }
                    "reordering" if n % 10 < 2 => {
                        let mut saved = held.lock().unwrap();
                        if let Some(previous) = saved.take() {
                            let current = info.buffer_mut().unwrap();
                            let next = std::mem::replace(current, previous);
                            if pad.peer().unwrap().chain(next).is_ok() {
                                affected.fetch_add(1, Ordering::Relaxed);
                            }
                        } else {
                            *saved = info.buffer().cloned();
                            return gst::PadProbeReturn::Drop;
                        }
                    }
                    "80% bandwidth" | "64 kbps Opus" => {
                        let mut bucket = budget.lock().unwrap();
                        let now = std::time::Instant::now();
                        bucket.1 = (bucket.1 + now.duration_since(bucket.0).as_secs_f64() * rate)
                            .min(2800.);
                        bucket.0 = now;
                        let size = info.buffer().unwrap().size() as f64;
                        if size > bucket.1 {
                            affected.fetch_add(1, Ordering::Relaxed);
                            return gst::PadProbeReturn::Drop;
                        }
                        bucket.1 -= size;
                    }
                    "encoder stalls" if n.is_multiple_of(50) => {
                        std::thread::sleep(Duration::from_millis(250));
                        affected.fetch_add(1, Ordering::Relaxed);
                    }
                    _ => {}
                }
                gst::PadProbeReturn::Ok
            })
            .unwrap();
        call.measure(mode, 8, !reduced).await;
        pad.remove_probe(probe);
        let changed = counter.load(Ordering::Relaxed);
        eprintln!("{mode}: {changed} interventions");
        if reduced {
            assert_eq!(
                budget_control.update(std::time::Instant::now(), 600, Some(728000)),
                128
            );
            assert_eq!(budget_control.encoder.property::<i32>("bitrate"), 128000);
        } else {
            assert!(changed > 0, "impairment did not run");
        }
        call.pump(Duration::from_millis(500)).await;
        call.measure("recovery", 3, false).await;
    }
    call.finish();
}

#[tokio::test]
#[ignore = "simultaneous hardware and software encoder load"]
async fn audio_under_encoder_load() {
    if !super::video_codec_inventory()
        .iter()
        .any(|c| c.codec == VideoCodecId::H264 && c.available && c.hardware)
        || gst::ElementFactory::find("nvh264enc").is_none()
    {
        eprintln!("skipping: NVENC unavailable");
        return;
    }
    struct Load(gst::Element);
    impl Drop for Load {
        fn drop(&mut self) {
            let _ = self.0.set_state(gst::State::Null);
        }
    }
    let mut call = Call::start().await;
    let mut loads = Vec::new();
    for encoder in [
        "nvh264enc",
        "nvh264enc",
        "nvh264enc",
        "vp8enc deadline=1 threads=4",
        "vp8enc deadline=1 threads=4",
    ] {
        let description = format!(
            "videotestsrc pattern=ball ! video/x-raw,width=2560,height=1440,framerate=60/1 ! {encoder} ! fakesink name=out sync=false"
        );
        let pipeline = Load(gst::parse::launch(&description).unwrap());
        pipeline.0.set_state(gst::State::Playing).unwrap();
        loads.push(pipeline);
    }
    for _ in 0..3 {
        call.measure("encoder load", 10, false).await;
    }
    for load in &loads {
        let sink = load
            .0
            .downcast_ref::<gst::Bin>()
            .unwrap()
            .by_name("out")
            .unwrap();
        let rendered = sink
            .property::<gst::Structure>("stats")
            .get::<u64>("rendered")
            .unwrap();
        eprintln!("load frames: {rendered}");
        assert!(rendered > 300);
    }
    drop(loads);
    call.measure("post-load", 3, false).await;
    call.finish();
}
