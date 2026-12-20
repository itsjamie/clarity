//! Opt-in relay-only acceptance test against an isolated local TURN server.
//! See docs/NATIVE.md. Never point the test at a production relay.

use std::time::Duration;

use clarity_core::{TurnConfig, TurnCredentialService};
use clarity_media::{
    AudioCapture, Broadcast, BroadcastConfig, BroadcastEvent, EncoderSettings, FrameSink, Playback,
    PlaybackConfig, PlaybackEvent, SourceConfig, SyntheticSource, VideoCodecId,
};
use clarity_protocol::IceConfiguration;
use time::OffsetDateTime;
use tokio::sync::mpsc::UnboundedReceiver;

fn credentials(ttl: i64) -> (IceConfiguration, IceConfiguration) {
    let host = std::env::var("TURN_HOST").expect("set TURN_HOST to 127.0.0.1");
    assert_eq!(host, "127.0.0.1", "use an isolated loopback TURN fixture");
    let port: u16 = std::env::var("TURN_PORT")
        .expect("set TURN_PORT")
        .parse()
        .unwrap();
    let secret = std::env::var("TURN_SHARED_SECRET").expect("set a disposable TURN_SHARED_SECRET");
    assert!(!secret.is_empty());
    let service = TurnCredentialService::new(TurnConfig {
        urls: vec![format!("turn:{host}:{port}?transport=tcp")],
        shared_secret: secret.into(),
        credential_ttl: time::Duration::seconds(ttl),
    });
    let now = OffsetDateTime::now_utc();
    (
        service.issue("native-presenter", now).unwrap(),
        service.issue("native-viewer", now).unwrap(),
    )
}

struct Viewer {
    id: &'static str,
    playback: Playback,
    events: UnboundedReceiver<PlaybackEvent>,
    sink: FrameSink,
}

impl Viewer {
    fn start(host: &Broadcast, id: &'static str, ice: IceConfiguration) -> Self {
        let sink = FrameSink::default();
        let (playback, events) = Playback::start(PlaybackConfig {
            frames: Some(sink.clone()),
            native: None,
            audio_samples: None,
            ice,
            force_relay: true,
        })
        .expect("native playback");
        host.add_viewer(
            id,
            EncoderSettings {
                bitrate_kbps: 500,
                adaptive: false,
            },
        )
        .expect("presenter peer");
        Self {
            id,
            playback,
            events,
            sink,
        }
    }

    /// Only exchange relay candidates. Require decoded frames *after* the
    /// answer. A restart may retain existing allocations, so the final fresh
    /// pair also proves the rotated credentials can create new allocations.
    async fn verify(
        &mut self,
        host: &Broadcast,
        host_events: &mut UnboundedReceiver<BroadcastEvent>,
        restart: bool,
    ) {
        let mut host_relay = false;
        let mut viewer_relay = false;
        let mut offered = false;
        let mut answered = false;
        let mut frames = 0;
        let mut tick = tokio::time::interval(Duration::from_millis(250));
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        let deadline = tokio::time::Instant::now() + Duration::from_secs(35);
        loop {
            tokio::select! {
                _ = tokio::time::sleep_until(deadline) => panic!(
                    "relay timeout peer={} restart={restart} host_relay={host_relay} viewer_relay={viewer_relay} offered={offered} answered={answered} frames={frames}", self.id),
                _ = tick.tick(), if answered => {
                    if let Some(frame) = self.sink.lock().unwrap().take() {
                        assert_eq!((frame.width, frame.height), (320, 240));
                        frames += 1;
                    }
                    if frames >= 5 && (restart || (host_relay && viewer_relay)) {
                        eprintln!("relay peer={} restart={restart} host_relay={host_relay} viewer_relay={viewer_relay} decoded_samples={frames}", self.id);
                        return;
                    }
                }
                event = host_events.recv() => match event.expect("presenter alive") {
                    BroadcastEvent::Offer { peer_id, sdp, ice_restart } if peer_id == self.id => {
                        self.playback.accept_offer(&sdp).expect("apply offer");
                        offered |= ice_restart == restart;
                    }
                    BroadcastEvent::IceCandidate { peer_id, candidate, sdp_m_line_index }
                        if peer_id == self.id && candidate.contains(" typ relay") => {
                        host_relay = true;
                        self.playback.add_remote_candidate(sdp_m_line_index, &candidate);
                    }
                    BroadcastEvent::Ended { .. } => panic!("presenter stopped"),
                    _ => {}
                },
                event = self.events.recv() => match event.expect("viewer alive") {
                    PlaybackEvent::Answer { sdp } => {
                        host.accept_answer(self.id, &sdp).expect("apply answer");
                        if offered {
                            answered = true;
                            self.sink.lock().unwrap().take();
                        }
                    }
                    PlaybackEvent::IceCandidate { candidate, sdp_m_line_index } if candidate.contains(" typ relay") => {
                        viewer_relay = true;
                        host.add_remote_candidate(self.id, sdp_m_line_index, &candidate);
                    }
                    PlaybackEvent::Ended { .. } => panic!("viewer stopped"),
                    _ => {}
                },
            }
        }
    }
}

#[tokio::test]
#[ignore = "requires an isolated loopback TURN REST fixture"]
async fn relay_rotation() {
    clarity_media::ensure_gstreamer().expect("GStreamer required");
    let (initial_host, initial_viewer) = credentials(20);
    let expires = OffsetDateTime::parse(
        &initial_host.expires_at,
        &time::format_description::well_known::Rfc3339,
    )
    .unwrap();
    let (broadcast, mut events) = Broadcast::start(BroadcastConfig {
        source: SourceConfig::Synthetic(SyntheticSource {
            width: 320,
            height: 240,
            frame_rate: 15,
        }),
        audio: AudioCapture::Disabled,
        video_codecs: vec![VideoCodecId::Vp8],
        frame_rate: 15,
        ice: initial_host,
        force_relay: true,
        preview_frames: None,
        capture_ceiling: None,
    })
    .expect("native broadcast");
    let mut viewer = Viewer::start(&broadcast, "first", initial_viewer);
    viewer.verify(&broadcast, &mut events, false).await;

    let (fresh_host, fresh_viewer) = credentials(120);
    broadcast.set_ice(&fresh_host);
    let delay = expires + time::Duration::seconds(1) - OffsetDateTime::now_utc();
    tokio::time::sleep(Duration::try_from(delay).unwrap_or_default()).await;
    assert!(OffsetDateTime::now_utc() > expires);
    assert!(viewer.playback.prepare_restart(&fresh_viewer));
    assert!(broadcast.restart_ice(viewer.id));
    viewer.verify(&broadcast, &mut events, true).await;
    broadcast.remove_viewer(viewer.id);
    viewer.playback.close();

    let mut fresh = Viewer::start(&broadcast, "replacement", fresh_viewer);
    fresh.verify(&broadcast, &mut events, false).await;
    fresh.playback.close();
    broadcast.close();
    assert!(clarity_media::drain_teardowns(Duration::from_secs(30)));
}
