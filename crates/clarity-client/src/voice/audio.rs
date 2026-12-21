//! Keep explicitly selected endpoints pinned for the lifetime of a call.
//! The monitor belongs to the supervisor, including during reconnects.
use super::*;

const INTERVAL: Duration = Duration::from_secs(2);
const PREFLIGHT: Duration = Duration::from_secs(15);
const RECHECK: Duration = Duration::from_secs(3);
// A blocking driver call may outlive cancellation. Keep the permit on
// the blocking thread so repeated joins cannot pile up stuck workers.
static SCAN: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(1);

pub(super) async fn guard(
    input: &VoiceInput,
    output: &VoiceOutput,
    call: impl Future<Output = Failure>,
) -> Failure {
    let mic = match input {
        VoiceInput::Microphone { device, .. } => device.as_ref(),
        VoiceInput::Test(_) => None,
    };
    let speakers = match output {
        VoiceOutput::Speakers { device, .. } => device.as_ref(),
        VoiceOutput::Test { .. } => None,
    };
    if mic.is_none() && speakers.is_none() {
        return call.await;
    }
    monitor(call, || async {
        let permit = SCAN.acquire().await.expect("audio monitor");
        matches!(
            tokio::task::spawn_blocking(move || {
                let _permit = permit;
                VoiceDevices::discover()
            }).await,
            Ok(Ok(devices)) if present(mic, &devices.inputs) && present(speakers, &devices.outputs)
        )
    })
    .await
}

fn present<T: Eq>(chosen: Option<&T>, devices: &[T]) -> bool {
    chosen.is_none_or(|device| devices.contains(device))
}

async fn monitor<F: Future<Output = bool>>(
    call: impl Future<Output = Failure>,
    scan: impl Fn() -> F,
) -> Failure {
    let check = |limit| timeout(limit, scan());
    // Never dial with a stale picker snapshot. A timed-out scan cannot
    // update another call and no further work is queued behind it.
    if !matches!(check(PREFLIGHT).await, Ok(true)) {
        return Failure::Audio;
    }
    let loss = async {
        loop {
            tokio::time::sleep(INTERVAL).await;
            if !matches!(check(RECHECK).await, Ok(true)) {
                return Failure::Audio;
            }
        }
    };
    tokio::select! {
        biased;
        reason = loss => reason,
        reason = call => reason,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::Cell, future::pending};

    #[tokio::test]
    #[ignore = "requires installed input and output endpoints, no capture"]
    async fn named_voice_routes_survive_preflight_and_repeat_scans() {
        let start = Instant::now();
        let devices = VoiceDevices::discover().unwrap();
        println!("initial discovery {:?}", start.elapsed());
        let mic = VoiceInput::Microphone {
            device: Some(devices.inputs[0].clone()),
            processing: VoiceProcessing::OFF,
        };
        let speakers = VoiceOutput::Speakers {
            device: Some(devices.outputs[0].clone()),
            echo_cancel: false,
        };
        for _ in 0..3 {
            let start = Instant::now();
            let reason = guard(&mic, &speakers, async { LOST }).await;
            assert_eq!(reason, LOST);
            println!("route check {:?}", start.elapsed());
        }
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    #[ignore = "requires the private PulseAudio server from scripts/test-linux-voice-devices.sh"]
    async fn losing_a_named_pulse_route_stops_the_call_and_blocks_stale_rejoin() {
        use std::process::Command;

        let socket = std::env::var("CLARITY_TEST_PULSE_SOCKET").expect("private test socket");
        assert_eq!(
            std::env::var("PULSE_SERVER").unwrap(),
            format!("unix:{socket}")
        );
        let pactl = |args: &[&str]| {
            let result = Command::new("pactl").args(args).output().unwrap();
            assert!(result.status.success(), "virtual audio setup failed");
            String::from_utf8(result.stdout).unwrap().trim().to_owned()
        };
        let initial = VoiceDevices::discover().unwrap();
        // The null sink also exposes a monitor. It must never be a microphone.
        assert_eq!((initial.inputs.len(), initial.outputs.len()), (1, 1));
        for (module, name) in [
            ("module-null-source", "source_name=clarity_mic"),
            ("module-null-sink", "sink_name=clarity_speakers"),
        ] {
            let load = || pactl(&["load-module", module, name]);
            let id = load();
            let devices = VoiceDevices::discover().unwrap();
            let added = |now: &[AudioDevice], before: &[AudioDevice]| {
                now.iter().find(|d| !before.contains(d)).cloned()
            };
            let mic = added(&devices.inputs, &initial.inputs);
            let speakers = added(&devices.outputs, &initial.outputs);
            assert_eq!(mic.is_some(), module == "module-null-source");
            assert_eq!(speakers.is_some(), module == "module-null-sink");
            let input = VoiceInput::Microphone {
                device: mic,
                processing: VoiceProcessing::OFF,
            };
            let output = VoiceOutput::Speakers {
                device: speakers,
                echo_cancel: false,
            };
            let removed = Cell::new(false);
            let call = async {
                pactl(&["unload-module", &id]);
                removed.set(true);
                pending().await
            };
            let reason = timeout(Duration::from_secs(10), guard(&input, &output, call))
                .await
                .expect("selected route vanished");
            assert!(removed.get(), "preflight must succeed before removal");
            assert_eq!(reason, Failure::Audio);
            let remaining = VoiceDevices::discover().unwrap();
            assert!(remaining.inputs == initial.inputs && remaining.outputs == initial.outputs);
            assert_eq!(
                guard(&input, &output, async { panic!("dial with stale route") }).await,
                Failure::Audio
            );
            let restored = load();
            assert_eq!(guard(&input, &output, async { LOST }).await, LOST);
            pactl(&["unload-module", &restored]);
        }
    }

    #[test]
    fn voice_device_never_falls_back_to_another_endpoint() {
        assert!(present(None, &[2]));
        assert!(present(Some(&1), &[2, 1]));
        assert!(!present(Some(&1), &[2]));
        assert!(!present(Some(&1), &[]));
    }

    #[tokio::test(start_paused = true)]
    async fn missing_or_stalled_preflight_never_dials() {
        let dial = || async { panic!("dial with missing audio") };
        assert_eq!(monitor(dial(), || async { false }).await, Failure::Audio);
        assert_eq!(monitor(dial(), pending).await, Failure::Audio);
    }

    #[tokio::test(start_paused = true)]
    async fn a_stalled_rescan_ends_the_call_without_another_scan() {
        let first = Cell::new(true);
        let before = Instant::now();
        let result = monitor(pending(), || async {
            if first.replace(false) {
                true
            } else {
                pending().await
            }
        })
        .await;
        assert_eq!(result, Failure::Audio);
        assert_eq!(before.elapsed(), INTERVAL + RECHECK);
    }

    #[tokio::test(start_paused = true)]
    async fn loss_drops_active_worker_and_cannot_restore_an_old_permission() {
        let (permission, retired) = oneshot::channel::<()>();
        let active = async move {
            let _permission = permission;
            pending().await
        };
        let scans = Cell::new(0);
        let reason = monitor(active, || async {
            scans.set(scans.get() + 1);
            scans.get() < 3
        })
        .await;
        assert_eq!(reason, Failure::Audio);
        assert!(retired.await.is_err());
        assert_eq!(scans.get(), 3);
        assert_eq!(monitor(async { LOST }, || async { true }).await, LOST);
    }
}
