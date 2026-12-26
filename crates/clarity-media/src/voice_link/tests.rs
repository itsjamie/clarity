use super::*;
use crate::{VoiceInput, VoiceOutput, VoicePublisher, VoiceTxEvent};

/// Negotiate the standby and the direct WebRTC connections together. A
/// decoded microphone on one must not require a single RTP buffer on the other.
#[tokio::test]
async fn peer_microphone_only_reaches_the_server_when_forwarding_is_selected() {
    let ice = IceConfiguration {
        ice_servers: vec![],
        expires_at: String::new(),
    };
    let (server, mut server_events) = VoiceReceiver::new(&ice, VoiceOutput::Test).unwrap();
    let (capture, mut capture_events) = VoicePublisher::new(&ice, VoiceInput::TEST).unwrap();
    let outputs = capture.peer_outputs().unwrap();
    let offer = capture.offer().await.unwrap();
    capture
        .answer(&server.answer(&offer).await.unwrap())
        .await
        .unwrap();
    let source = PeerSource::Microphone;
    let (player, _events) = VoiceReceiver::new(&ice, VoiceOutput::Test).unwrap();
    let (receiver, mut incoming) =
        PeerTransport::listen(&player, &ice, "peer-a", &source, true).unwrap();
    let (sender, mut outgoing) = PeerTransport::send(&outputs, &ice, &source, true).unwrap();
    receiver.playback(false, 1.0, None);
    let answer = receiver
        .describe(&sender.offer().await.unwrap())
        .await
        .unwrap()
        .unwrap();
    assert!(sender.describe(&answer).await.unwrap().is_none());
    let mut direct = 0;
    tokio::time::timeout(Duration::from_secs(15), async {
        loop {
            tokio::select! {
                event = server_events.recv() => match event.unwrap() {
                    VoiceRxEvent::Candidate {line, value} => capture.candidate(line, &value),
                    VoiceRxEvent::Audio { .. } => {
                        assert!(direct >= 5, "microphone leaked onto the standby connection");
                        break;
                    }
                    VoiceRxEvent::Connected | VoiceRxEvent::Speech { .. } => {}
                    _ => panic!("server receiver failed"),
                },
                event = capture_events.recv() => match event.unwrap() {
                    VoiceTxEvent::Candidate {line, value} => server.candidate(line, &value),
                    VoiceTxEvent::Connected => {}
                    _ => panic!("capture failed"),
                },
                event = incoming.recv() => match event.unwrap() {
                    VoiceRxEvent::Candidate {line, value} => sender.candidate(line, value),
                    VoiceRxEvent::Audio { track, .. } => {
                        assert_eq!(track, "peer-a");
                        direct += 1;
                        if direct == 5 { outputs.forward(std::slice::from_ref(&source)); }
                    }
                    VoiceRxEvent::Connected | VoiceRxEvent::Speech { .. } => {}
                    _ => panic!("peer receiver failed"),
                },
                event = outgoing.recv() => match event.unwrap() {
                    VoiceRxEvent::Candidate {line, value} => receiver.candidate(line, value),
                    VoiceRxEvent::Connected => {}
                    _ => panic!("sender failed"),
                },
            }
        }
    })
    .await
    .unwrap_or_else(|_| panic!("timed out after {direct} direct audio events"));
    outputs.forward(&[]);
    // Use the same stats path as the live call. A connected sender with no
    // usable RTCP report could never detect a saturated direct upload.
    tokio::time::timeout(Duration::from_secs(12), async {
        while sender.upload_limited().is_none() {
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    })
    .await
    .expect("expected fresh peer microphone feedback");
    drop((sender, receiver, capture, server, player));
    assert!(crate::drain_teardowns(Duration::from_secs(10)));
}
