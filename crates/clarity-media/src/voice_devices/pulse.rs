//! Only run with the private virtual server in test-linux-voice-devices.sh.
use super::VoiceDevices;
use crate::{
    VoiceInput, VoiceOutput, VoiceProcessing, VoicePublisher, VoiceReceiver, VoiceRxEvent,
    VoiceTxEvent,
};
use clarity_protocol::IceConfiguration;
use std::{
    io::Read,
    process::{Child, Command, Stdio},
    sync::{
        Arc,
        atomic::{AtomicI16, Ordering},
    },
    time::Duration,
};
use tokio::{sync::mpsc, time::timeout};

// Read the sink monitor independently of the decoder. Require fresh PCM
// during silence too, so a hung monitor cannot pass a mute assertion.
struct Monitor {
    process: Child,
    levels: mpsc::Receiver<i16>,
    peak: Arc<AtomicI16>,
}

impl Drop for Monitor {
    fn drop(&mut self) {
        let _ = self.process.kill();
        let _ = self.process.wait();
    }
}

impl Monitor {
    fn start(device: &str) -> Self {
        let mut process = Command::new("parec")
            .args([
                "--raw",
                "--latency-msec=40",
                "--format=s16le",
                "--rate=16000",
                "--channels=1",
                "--device",
                device,
            ])
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut pcm = process.stdout.take().unwrap();
        let (tx, levels) = mpsc::channel(32);
        let peak = Arc::new(AtomicI16::new(0));
        let highest = peak.clone();
        std::thread::spawn(move || {
            let mut frame = [0; 640]; // 20 ms at 16 kHz
            while pcm.read_exact(&mut frame).is_ok() {
                let peak = frame
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|bytes| i16::from_le_bytes(*bytes).saturating_abs())
                    .max()
                    .unwrap();
                highest.fetch_max(peak, Ordering::Relaxed);
                let _ = tx.try_send(peak);
            }
        });
        Self {
            process,
            levels,
            peak,
        }
    }

    async fn expect(&mut self, audible: bool, phase: &str) {
        while self.levels.try_recv().is_ok() {}
        timeout(Duration::from_secs(5), async {
            let mut consecutive = 0;
            while let Some(peak) = self.levels.recv().await {
                let matches = if audible { peak > 1000 } else { peak < 100 };
                if matches {
                    consecutive += 1;
                    if consecutive == 50 {
                        return;
                    }
                } else {
                    consecutive = 0;
                }
            }
            panic!("monitor stopped during {phase}");
        })
        .await
        .unwrap_or_else(|_| panic!("unexpected output during {phase}"));
    }
}

#[tokio::test]
#[ignore = "requires the private virtual PulseAudio server"]
async fn named_voice_reaches_only_the_selected_sink_and_respects_mute() {
    check_playback(false).await;
}

#[tokio::test]
#[ignore = "requires the private virtual PulseAudio server and echo probe"]
async fn echo_reference_mix_reaches_only_the_selected_sink_and_respects_mute() {
    check_playback(true).await;
}

async fn check_playback(echo_cancel: bool) {
    let socket = std::env::var("CLARITY_TEST_PULSE_SOCKET").expect("private test socket");
    assert_eq!(
        std::env::var("PULSE_SERVER").unwrap(),
        format!("unix:{socket}")
    );
    let devices = VoiceDevices::discover().unwrap();
    let input = devices
        .inputs
        .into_iter()
        .find(|d| d.id == "clarity_tone")
        .unwrap();
    let output = devices
        .outputs
        .into_iter()
        .find(|d| d.id == "clarity_selected_out")
        .unwrap();
    let mut selected = Monitor::start("clarity_selected_out.monitor");
    let mut default = Monitor::start("clarity_default_out.monitor");
    let ice = IceConfiguration {
        ice_servers: vec![],
        expires_at: String::new(),
    };
    let (rx, mut incoming) = VoiceReceiver::new(
        &ice,
        VoiceOutput::Speakers {
            device: Some(output),
            echo_cancel,
        },
    )
    .unwrap();
    let (tx, mut outgoing) = VoicePublisher::new_gated(
        &ice,
        VoiceInput::Microphone {
            device: Some(input),
            processing: VoiceProcessing::OFF,
        },
    )
    .unwrap();
    tx.answer(&rx.answer(&tx.offer().await.unwrap()).await.unwrap())
        .await
        .unwrap();
    timeout(Duration::from_secs(8), async {
        loop {
            tokio::select! {
                event = incoming.recv() => match event.unwrap() {
                    VoiceRxEvent::Candidate { line, value } => tx.candidate(line, &value),
                    VoiceRxEvent::Connected => break,
                    _ => panic!("unexpected receiver event before unmute"),
                },
                event = outgoing.recv() => match event.unwrap() {
                    VoiceTxEvent::Candidate { line, value } => rx.candidate(line, &value),
                    VoiceTxEvent::Connected => {},
                    _ => panic!("publisher failed"),
                },
            }
        }
    })
    .await
    .expect("connect virtual voice endpoints");
    selected.expect(false, "initial gate").await;
    assert!(selected.peak.load(Ordering::Relaxed) < 100);
    assert!(tx.open_gain());
    selected.expect(true, "unmute").await;
    default.expect(false, "default speaker isolation").await;
    rx.set_deafened(true);
    selected.expect(false, "deafen").await;
    rx.set_deafened(false);
    selected.expect(true, "restore playback").await;
    tx.set_muted(true);
    selected.expect(false, "self mute").await;
    tx.set_muted(false);
    selected.expect(true, "resume microphone").await;
    assert!(
        default.peak.load(Ordering::Relaxed) < 100,
        "audio leaked to default output"
    );
}
