use super::super::peer_socket::{MediaRoom, Outbox};
use super::*;
use clarity_protocol::MediaPreference;
use sha2::{Digest, Sha256};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

#[test]
fn a_ticket_connects_once_and_only_before_entering_its_assigned_room() {
    let room = MediaRoom::default();
    let id = Uuid::new_v4();
    let cancel = CancellationToken::new();
    let digest = Sha256::digest("one").into();
    let mut access = Access::new("one");
    assert!(access.claim_screen(&[1; 32], &cancel).is_none());
    let mut receiver = access.claim_screen(&digest, &cancel).unwrap();
    assert!(access.claim_screen(&digest, &cancel).is_none());
    assert!(receiver.try_recv().is_err());
    assert!(
        access
            .claim(&digest, MediaPreference::Server, &cancel)
            .is_none()
    );
    assert!(room.enter(id, &mut access).is_some());
    assert!(
        matches!(receiver.try_recv().unwrap(), ScreenEvent::Update { screens, upload: clarity_protocol::ScreenUpload::Off } if screens.is_empty())
    );
    assert!(access.claim_screen(&digest, &cancel).is_none());
    assert!(room.enter(id, &mut access).is_none());
    assert!(receiver.try_recv().is_err());
    room.leave(id);
    assert!(receiver.is_closed());
    let mut unused = Access::new("one");
    assert!(room.enter(id, &mut unused).is_some());
    assert!(unused.claim_screen(&digest, &cancel).is_none());
    assert!(!cancel.is_cancelled());
}

#[test]
fn missed_updates_revoke_the_stalled_connection_instead_of_leaving_media_running() {
    let stop = CancellationToken::new();
    let (tx, mut rx) = mpsc::channel(1);
    let outbox = Outbox {
        tx,
        stop: stop.clone(),
    };
    let event = ScreenEvent::Welcome {
        identity: "only this grant".into(),
    };
    outbox.send(event.clone());
    assert!(!stop.is_cancelled());
    outbox.send(event);
    assert!(stop.is_cancelled());
    assert!(rx.try_recv().is_ok());
    assert!(rx.try_recv().is_err());
}
