use super::*;

#[test]
fn a_ticket_connects_once_and_only_before_entering_its_assigned_room() {
    let room = MediaRoom::default();
    let id = Uuid::new_v4();
    let cancel = CancellationToken::new();
    let digest = Sha256::digest("one").into();
    let mut access = Access::new("one");
    let pref = MediaPreference::Server;
    assert!(access.claim(&[1; 32], pref, &cancel).is_none());
    let mut receiver = access.claim(&digest, pref, &cancel).unwrap();
    assert!(access.claim(&digest, pref, &cancel).is_none());
    assert!(receiver.try_recv().is_err());
    assert!(access.claim_screen(&digest, &cancel).is_none());
    assert!(room.enter(id, &mut access).is_some());
    let PeerEvent::Layout {
        members,
        preference,
        links,
        ..
    } = receiver.try_recv().unwrap()
    else {
        panic!()
    };
    assert_eq!(members[0].identity, id.to_string());
    assert_eq!(preference, pref);
    assert!(links.is_empty());
    assert!(access.claim(&digest, pref, &cancel).is_none());
    assert!(room.enter(id, &mut access).is_none());
    assert!(receiver.try_recv().is_err());
    room.leave(id);
    assert!(receiver.is_closed());
    let mut unused = Access::new("one");
    assert!(room.enter(id, &mut unused).is_some());
    assert!(unused.claim(&digest, pref, &cancel).is_none());
    assert!(!cancel.is_cancelled());
}

#[test]
fn missed_plans_revoke_the_stalled_connection_instead_of_leaving_media_running() {
    let stop = CancellationToken::new();
    let (tx, mut rx) = mpsc::channel(1);
    let outbox = Outbox {
        tx,
        stop: stop.clone(),
    };
    let event = PeerEvent::Welcome {
        identity: "only this grant".into(),
    };
    outbox.send(event.clone());
    assert!(!stop.is_cancelled());
    outbox.send(event);
    assert!(stop.is_cancelled());
    assert!(rx.try_recv().is_ok());
    assert!(rx.try_recv().is_err());
}

#[test]
fn membership_revocation_retires_the_link_before_any_delayed_signals() {
    use clarity_protocol::{MediaRoute, PeerMedia, PeerSignal};
    let room = MediaRoom::default();
    let join = |ticket: &str| {
        let id = Uuid::new_v4();
        let mut access = Access::new(ticket);
        let rx = access
            .claim(
                &Sha256::digest(ticket).into(),
                MediaPreference::Automatic,
                &CancellationToken::new(),
            )
            .unwrap();
        assert!(room.enter(id, &mut access).is_some());
        (id, rx)
    };
    let (sender, mut sent) = join("a");
    let (other, mut received) = join("b");
    let publish = PeerRequest::Publish {
        media: PeerMedia {
            microphone: true,
            ..Default::default()
        },
    };
    room.apply(&sender.to_string(), publish.clone());
    let _ = received.try_recv().unwrap();
    let PeerEvent::Layout { links, .. } = received.try_recv().unwrap() else {
        panic!()
    };
    let MediaRoute::Peer { id } = &links[0].route else {
        panic!()
    };
    room.leave(sender);
    assert!(sent.is_closed());
    while sent.try_recv().is_ok() {}
    let PeerEvent::Layout { links, members, .. } = received.try_recv().unwrap() else {
        panic!()
    };
    assert!(links.is_empty());
    assert_eq!(members.len(), 1);
    let late = PeerRequest::Signal {
        link: id.clone(),
        signal: PeerSignal::Offer {
            sdp: "v=0\r\nm=audio 9 UDP/TLS/RTP/SAVPF 111\r\n".into(),
        },
    };
    room.apply(&sender.to_string(), late.clone());
    room.apply(&sender.to_string(), publish);
    room.apply(&other.to_string(), late);
    assert!(received.try_recv().is_err());
    assert!(sent.try_recv().is_err());
}
