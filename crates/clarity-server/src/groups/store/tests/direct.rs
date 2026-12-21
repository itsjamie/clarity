use super::*;
use clarity_protocol::DirectState;

fn request(group: &str, n: u8) -> GroupCommand {
    RequestDirect {
        group_id: group.into(),
        code: identity(n),
    }
}
fn pair(db: &mut Store, group: &str) -> Channel {
    db.act(1, request(group, 2)).unwrap();
    let pending = db.groups(2).pop().unwrap();
    assert!(matches!(
        pending.direct.unwrap().state,
        DirectState::Incoming
    ));
    db.act(
        2,
        AcceptDirect {
            id: pending.id.clone(),
        },
    )
    .unwrap();
    let active = db.groups(1).pop().unwrap();
    assert_eq!(active.id, pending.id);
    assert!(matches!(active.direct.unwrap().state, DirectState::Active));
    assert_eq!(active.channels.len(), 1);
    assert!(active.members.is_empty());
    Channel {
        group: active.id,
        id: active.channels[0].id.clone(),
    }
}

#[test]
fn pending_requests_need_shared_membership_and_only_the_recipient_can_accept() {
    let mut db = Store::memory();
    let g = db.create();
    assert!(db.act(1, request(&g, 2)).is_err());
    db.add(2, &g);
    db.add(3, &g);
    assert!(db.act(1, request(&g, 1)).is_err());
    db.act(1, request(&g, 2)).unwrap();
    db.act(1, request(&g, 2)).unwrap();
    assert_eq!(db.groups(1).len(), 2);
    assert_eq!(db.groups(3).len(), 1);
    let pending = db.groups(1).pop().unwrap();
    assert!(pending.channels.is_empty());
    assert!(matches!(
        pending.direct.unwrap().state,
        DirectState::Outgoing
    ));
    let id = pending.id;
    let accept = AcceptDirect { id: id.clone() };
    let dismiss = DismissDirect { id: id.clone() };
    for n in [1, 3] {
        assert!(db.act(n, accept.clone()).is_err());
    }
    assert!(db.act(3, dismiss.clone()).is_err());
    assert!(db.act(2, request(&g, 1)).is_err());
    db.act(2, dismiss).unwrap();
    db.act(1, request(&g, 2)).unwrap();
    assert!(db.act(2, accept).is_err());
    db.act(2, Leave { group_id: g }).unwrap();
    assert_eq!(db.groups(1).len(), 1);
    assert!(db.groups(2).is_empty());
}

#[test]
fn no_group_management_or_third_party_access_even_with_known_ids() {
    let mut db = Store::memory();
    let g = db.create();
    db.add(2, &g);
    db.add(3, &g);
    let chat = pair(&mut db, &g);
    let group_id = chat.group.clone();
    for n in [1, 2, 3] {
        for cmd in [
            CreateInvite {
                group_id: group_id.clone(),
                ttl_seconds: 60,
            },
            CreateChannel {
                group_id: group_id.clone(),
                name: "extra".into(),
                kind: ChannelKind::Voice,
            },
            DeleteChannel {
                group_id: group_id.clone(),
                channel_id: chat.id.clone(),
            },
            Leave {
                group_id: group_id.clone(),
            },
            Delete {
                group_id: group_id.clone(),
            },
            SetPresence {
                group_id: group_id.clone(),
                visible: true,
                include_voice: Some(true),
            },
            request(&group_id, 1),
            DismissDirect {
                id: group_id.clone(),
            },
        ] {
            assert!(db.act(n, cmd).is_err());
        }
    }
    assert!(db.act(2, request(&g, 1)).is_err());
    assert!(db.act(3, chat.post("intruder")).is_err());
    assert!(db.act(3, chat.history(None)).is_err());
    let (items, _) = page(db.act(1, chat.post("private")).unwrap());
    let id = &items[0].id;
    assert!(db.act(3, chat.mark(id)).is_err());
    assert!(db.act(3, chat.edit(id, 0, "overwrite")).is_err());
    assert!(db.act(3, chat.delete(id, 0)).is_err());
    assert_eq!(db.groups(3).len(), 1);
    db.act(1, Delete { group_id: g }).unwrap();
    assert_eq!(db.groups(2).len(), 1);
    assert_eq!(
        page(db.act(2, chat.history(None)).unwrap()).0[0].body,
        "private"
    );
}

#[test]
fn direct_offline_delivery_linked_read_and_blocks_survive_restart() {
    let path = std::env::temp_dir().join(format!("clarity-{}.sqlite", Uuid::new_v4()));
    let mut db = Store::open(&path).unwrap();
    let g = db.create();
    db.add(2, &g);
    let chat = pair(&mut db, &g);
    db.act(2, link(3)).unwrap();
    let (sent, _) = page(db.act(1, chat.post("offline")).unwrap());
    let id = &sent[0].id;
    drop(db);
    let mut db = Store::open(&path).unwrap();
    assert_eq!(chat.unread(&mut db, 2), 1);
    let (received, _) = page(db.delegated(3, 2, chat.history(None)).unwrap());
    assert_eq!(received[0].id, *id);
    db.delegated(3, 2, chat.mark(id)).unwrap();
    assert_eq!(chat.unread(&mut db, 2), 0);
    db.act(1, Block { code: identity(3) }).unwrap();
    assert!(db.delegated(3, 2, chat.post("blocked")).is_err());
    assert!(db.delegated(3, 2, chat.history(None)).is_err());
    assert!(db.act(2, chat.history(None)).is_ok());
    db.act(2, Block { code: identity(1) }).unwrap();
    drop(db);
    let mut db = Store::open(&path).unwrap();
    for n in [1, 2] {
        assert_eq!(db.groups(n).len(), 1);
        for cmd in [
            chat.history(None),
            chat.post("blocked"),
            chat.mark(id),
            chat.edit(id, 0, "hidden"),
            chat.delete(id, 0),
        ] {
            assert_eq!(db.act(n, cmd), Err(GroupError::Forbidden));
        }
    }
    db.act(2, Unblock { code: identity(1) }).unwrap();
    assert_eq!(
        page(db.act(2, chat.history(None)).unwrap()).0[0].body,
        "offline"
    );
    db.act(2, RevokeDevice { public_key: key(3) }).unwrap();
    assert!(db.delegated(3, 2, List).is_err());
    drop(db);
    std::fs::remove_file(path).unwrap();
}

#[test]
fn revoked_banned_and_blocked_signers_lose_pending_requests() {
    let mut db = Store::memory();
    let g = db.create();
    db.add(2, &g);
    db.add(3, &g);
    db.act(2, link(3)).unwrap();
    db.delegated(3, 2, request(&g, 1)).unwrap();
    db.act(2, RevokeDevice { public_key: key(3) }).unwrap();
    assert_eq!(db.groups(1).len(), 1);
    db.act(2, link(3)).unwrap();
    db.delegated(3, 2, request(&g, 1)).unwrap();
    db.act(1, Block { code: identity(3) }).unwrap();
    assert_eq!(db.groups(1).len(), 1);
    assert!(db.delegated(3, 2, request(&g, 1)).is_err());
    db.act(1, Unblock { code: identity(3) }).unwrap();
    db.delegated(3, 2, request(&g, 1)).unwrap();
    db.act(
        1,
        Ban {
            group_id: g.clone(),
            code: identity(3),
        },
    )
    .unwrap();
    assert_eq!(db.groups(1).len(), 1);
    assert!(db.delegated(3, 2, request(&g, 1)).is_err());
}

#[test]
fn hidden_last_membership_preserves_revocation_and_recovery_cancels_requests() {
    let mut db = Store::memory();
    let g = db.create();
    db.add(2, &g);
    db.add(3, &g);
    let chat = pair(&mut db, &g);
    db.act(2, link(4)).unwrap();
    db.act(2, request(&g, 3)).unwrap();
    let GroupReply::RecoveryIssued { token } = db.act(2, IssueRecovery).unwrap() else {
        panic!()
    };
    db.act(5, Recover { token }).unwrap();
    assert_eq!(db.groups(3).len(), 1);
    assert!(db.delegated(4, 2, chat.history(None)).is_err());
    db.delegated(5, 2, link(4)).unwrap();
    db.act(1, Delete { group_id: g }).unwrap();
    db.act(1, Block { code: identity(2) }).unwrap();
    assert_eq!(
        db.delegated(5, 2, List).unwrap(),
        GroupReply::Snapshot { groups: vec![] }
    );
    assert!(
        matches!(db.delegated(5,2,ListDevices),Ok(GroupReply::Devices{public_keys}) if public_keys == vec![key(4)])
    );
    db.delegated(5, 2, RevokeDevice { public_key: key(4) })
        .unwrap();
    db.act(1, Unblock { code: identity(2) }).unwrap();
    assert!(db.delegated(4, 2, chat.history(None)).is_err());
    assert!(db.delegated(5, 2, chat.history(None)).is_ok());
}

#[test]
fn request_limit_counts_distinct_peers_and_cancel_frees_one_slot() {
    let mut db = Store::memory();
    let g = db.create();
    for n in 2..=18 {
        db.add(n, &g);
    }
    for n in 2..=17 {
        db.act(1, request(&g, n)).unwrap();
    }
    assert_eq!(db.act(1, request(&g, 18)), Err(GroupError::LimitReached));
    db.act(1, request(&g, 2)).unwrap();
    let id = db.groups(2).pop().unwrap().id;
    db.act(1, DismissDirect { id }).unwrap();
    db.act(1, request(&g, 18)).unwrap();
    assert_eq!(db.groups(2).len(), 1);
    assert_eq!(db.groups(18).len(), 2);
}
