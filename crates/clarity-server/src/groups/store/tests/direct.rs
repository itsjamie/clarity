use super::*;
use clarity_protocol::DirectState;

fn request(group: &str, n: u8) -> GroupCommand {
    RequestDirect {
        group_id: group.into(),
        code: identity(n),
    }
}
pub(super) fn pair(db: &mut Store, group: &str) -> Channel {
    pair_with(db, group, 2)
}
fn pair_with(db: &mut Store, group: &str, other: u8) -> Channel {
    db.act(1, request(group, other)).unwrap();
    let pending = db
        .groups(other)
        .into_iter()
        .find(|g| {
            g.direct
                .as_ref()
                .is_some_and(|d| d.state == DirectState::Incoming)
        })
        .unwrap();
    assert!(matches!(
        pending.direct.unwrap().state,
        DirectState::Incoming
    ));
    db.act(
        other,
        AcceptDirect {
            id: pending.id.clone(),
        },
    )
    .unwrap();
    let active = db
        .groups(1)
        .into_iter()
        .find(|g| g.id == pending.id)
        .unwrap();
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
fn a_request_to_someone_who_blocked_you_waits_like_any_other() {
    let mut db = Store::memory();
    let g = db.create();
    db.add(2, &g);
    db.act(1, Block { code: identity(2) }).unwrap();
    let state = |db: &mut Store, n| db.groups(n).pop().unwrap().direct.map(|d| d.state);
    for _ in 0..2 {
        db.act(2, request(&g, 1)).unwrap();
        assert_eq!(state(&mut db, 2), Some(DirectState::Outgoing));
        assert_eq!(state(&mut db, 1), None);
    }
    let id = db.groups(2).pop().unwrap().id;
    for hidden in [AcceptDirect { id: id.clone() }, DismissDirect { id }] {
        assert!(db.act(1, hidden).is_err());
    }
    // Your own block still refuses, because you already know about it.
    assert_eq!(db.act(1, request(&g, 2)), Err(GroupError::Forbidden));
    db.act(1, Unblock { code: identity(2) }).unwrap();
    assert_eq!(state(&mut db, 1), Some(DirectState::Incoming));
}

#[test]
fn blocking_the_sender_of_a_pending_request_does_not_reveal_the_block() {
    let mut db = Store::memory();
    let g = db.create();
    db.add(2, &g);
    db.act(2, request(&g, 1)).unwrap();
    let before = db.groups(2);
    db.act(1, Block { code: identity(2) }).unwrap();
    assert_eq!(db.groups(2), before);
    assert_eq!(db.groups(1).len(), 1);
    db.act(1, Unblock { code: identity(2) }).unwrap();
    assert_eq!(db.groups(1).len(), 2);
    // A sender who blocks the recipient withdraws the request.
    db.act(2, Block { code: identity(1) }).unwrap();
    db.act(2, Unblock { code: identity(1) }).unwrap();
    for n in [1, 2] {
        assert_eq!(db.groups(n).len(), 1);
    }
}

#[test]
fn hidden_requests_from_blocked_people_leave_room_for_others() {
    let mut db = Store::memory();
    // One group cannot hold enough members to reach the request limit.
    db.create();
    db.create();
    let shared: Vec<_> = db.groups(1).into_iter().map(|g| g.id).collect();
    let group = |n: u8| &shared[usize::from(n % 2)];
    for n in 2..=34 {
        db.add(n, group(n));
    }
    for n in 2..=33 {
        db.act(1, Block { code: identity(n) }).unwrap();
        db.act(n, request(group(n), 1)).unwrap();
    }
    db.act(34, request(group(34), 1)).unwrap();
    assert_eq!(db.groups(1).len(), 3);
}

#[test]
fn a_request_hidden_by_the_callers_own_device_block_reads_as_blocked() {
    let mut db = Store::memory();
    let g = db.create();
    db.add(2, &g);
    db.add(3, &g);
    db.act(2, link(3)).unwrap();
    db.delegated(3, 2, request(&g, 1)).unwrap();
    assert_eq!(db.act(1, request(&g, 2)), Err(GroupError::Conflict));
    db.act(1, Block { code: identity(3) }).unwrap();
    assert_eq!(db.groups(1).len(), 1);
    assert_eq!(db.act(1, request(&g, 2)), Err(GroupError::Forbidden));
    db.act(1, Unblock { code: identity(3) }).unwrap();
    assert_eq!(db.act(1, request(&g, 2)), Err(GroupError::Conflict));
}

#[test]
fn linked_signer_cannot_dismiss_hidden_requests() {
    for (sender, recipient) in [(1, 2), (2, 1)] {
        for ban in [false, true] {
            let mut db = Store::memory();
            let group = db.create();
            db.add(2, &group);
            db.add(3, &group);
            db.act(2, link(3)).unwrap();
            db.act(sender, request(&group, recipient)).unwrap();
            let id = db.groups(2).pop().unwrap().id;
            let dismiss = DismissDirect { id };
            let restrict = if ban {
                Ban {
                    group_id: group,
                    code: identity(3),
                }
            } else {
                Block { code: identity(3) }
            };
            db.act(1, restrict).unwrap();
            // Hiding an outgoing request would disclose the recipient's block.
            if ban || sender == 1 {
                assert_eq!(
                    db.delegated(3, 2, dismiss.clone()),
                    Err(GroupError::NotFound)
                );
                db.act(2, dismiss).unwrap();
            } else {
                db.delegated(3, 2, dismiss).unwrap();
            }
            assert_eq!(db.groups(2).len(), 1);
        }
    }
}

#[test]
fn revocation_and_bans_cancel_requests_while_a_signer_block_hides_them() {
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
    db.delegated(3, 2, request(&g, 1)).unwrap();
    assert_eq!(db.groups(1).len(), 1);
    db.act(1, Unblock { code: identity(3) }).unwrap();
    assert_eq!(db.groups(1).len(), 2);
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
        matches!(db.delegated(5,2,ListDevices),Ok(GroupReply::Devices{public_keys,..}) if public_keys == vec![key(4)])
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

#[test]
fn ending_removes_all_sender_devices_and_leaves_a_read_only_archive_after_restart() {
    let path = std::env::temp_dir().join(format!("clarity-{}.sqlite", Uuid::new_v4()));
    let mut db = Store::open(&path).unwrap();
    let g = db.create();
    db.add(2, &g);
    db.add(3, &g);
    db.act(1, link(4)).unwrap();
    db.act(2, link(5)).unwrap();
    let old = pair(&mut db, &g);
    let (items, _) = page(db.act(1, old.post("from keeper")).unwrap());
    let first = &items[0].id;
    let mut post = old.post("old private post");
    if let PostMessage { reply_to, .. } = &mut post {
        *reply_to = Some(clarity_protocol::ReplyTarget {
            id: first.clone(),
            revision: 0,
        });
    }
    db.act(2, post.clone()).unwrap();
    let reaction = old.react(first, clarity_protocol::Reaction::Love, true);
    db.act(2, reaction.clone()).unwrap();
    let both = page(db.act(1, reaction.clone()).unwrap()).0;
    assert_eq!(both[0].reactions.as_ref().unwrap()[0].count, 2);
    let end = EndDirect {
        id: old.group.clone(),
    };
    let erase = EraseArchive {
        id: old.group.clone(),
    };
    assert!(db.act(3, end.clone()).is_err());
    assert!(db.act(1, erase.clone()).is_err());
    db.delegated(5, 2, end.clone()).unwrap();
    drop(db);
    let mut db = Store::open(&path).unwrap();
    for n in [2, 3] {
        assert_eq!(db.groups(n).len(), 1);
        assert!(db.act(n, old.history(None)).is_err());
        assert!(db.act(n, erase.clone()).is_err());
    }
    assert!(db.delegated(5, 2, old.history(None)).is_err());
    let archived = db.groups(1).pop().unwrap();
    let dm = archived.direct.unwrap();
    assert_eq!(dm.state, DirectState::Archived);
    assert_eq!(dm.ended_at, Some(100));
    assert_eq!(dm.peer, identity(2));
    assert!(archived.channels[0].notification_mode.is_none());
    let (saved, _) = page(db.delegated(4, 1, old.history(None)).unwrap());
    assert_eq!(saved.len(), 2);
    assert_eq!(saved[1].body, "old private post");
    let counts = saved[0].reactions.as_ref().unwrap();
    assert_eq!(counts.len(), 1);
    assert_eq!(counts[0].count, 1);
    assert!(counts[0].mine);
    assert!(db.act(1, reaction.clone()).is_err());
    assert!(db.act(2, reaction).is_err());
    assert!(
        matches!(&saved[1].reply,Some(clarity_protocol::ReplyPreview::Visible{excerpt,..}) if excerpt=="from keeper")
    );
    let search = SearchMessages {
        group_id: old.group.clone(),
        channel_id: old.id.clone(),
        query: "old private".into(),
        before: None,
    };
    assert!(db.delegated(5, 2, search.clone()).is_err());
    assert_eq!(
        page(db.delegated(4, 1, search).unwrap()).0,
        vec![saved[1].clone()]
    );
    assert!(
        saved
            .iter()
            .all(|m| m.unread.is_none() && m.mentioned.is_none())
    );
    for cmd in [
        end.clone(),
        post,
        old.mark(first),
        old.delete(first, 0),
        old.edit(first, 0, "new"),
        SetNotifications {
            group_id: old.group.clone(),
            channel_id: old.id.clone(),
            mode: clarity_protocol::NotificationMode::All,
        },
        CreateInvite {
            group_id: old.group.clone(),
            ttl_seconds: 60,
        },
        Delete {
            group_id: old.group.clone(),
        },
    ] {
        assert!(db.act(1, cmd).is_err());
    }
    let fresh = pair(&mut db, &g);
    assert_ne!(old.group, fresh.group);
    assert_ne!(old.id, fresh.id);
    assert!(page(db.act(2, fresh.history(None)).unwrap()).0.is_empty());
    assert!(db.act(2, end).is_err());
    db.act(2, Block { code: identity(1) }).unwrap();
    assert_eq!(db.groups(1).len(), 1);
    assert!(db.act(1, old.history(None)).is_err());
    assert!(db.act(1, erase.clone()).is_err());
    db.act(2, Unblock { code: identity(1) }).unwrap();
    db.delegated(4, 1, erase.clone()).unwrap();
    assert!(db.act(1, erase).is_err());
    assert!(db.act(1, old.history(None)).is_err());
    assert_eq!(
        db.0.query_row(
            "SELECT count(*) FROM channel_messages WHERE channel=?1",
            [&old.id],
            |row| row.get::<_, i64>(0)
        )
        .unwrap(),
        0
    );
    db.act(1, fresh.post("independent")).unwrap();
    assert_eq!(
        page(db.act(2, fresh.history(None)).unwrap()).0[0].body,
        "independent"
    );
    drop(db);
    std::fs::remove_file(path).unwrap();
}

#[test]
fn retired_last_memberships_revoke_grants_and_archived_history_paginates() {
    let mut db = Store::memory();
    let g = db.create();
    db.add(2, &g);
    let old = pair(&mut db, &g);
    db.act(1, link(3)).unwrap();
    db.act(2, link(4)).unwrap();
    for i in 0..31 {
        db.act(1, old.post(&format!("post {i}"))).unwrap();
    }
    db.act(1, Delete { group_id: g }).unwrap();
    db.act(
        1,
        EndDirect {
            id: old.group.clone(),
        },
    )
    .unwrap();
    assert!(db.delegated(3, 1, List).is_err());
    let (latest, more) = page(db.delegated(4, 2, old.history(None)).unwrap());
    assert!(more);
    let (first, more) = page(db.act(2, old.history(Some(latest[0].id.clone()))).unwrap());
    assert!(!more);
    assert_eq!(first[0].body, "post 0");
    db.act(2, EraseArchive { id: old.group }).unwrap();
    assert!(db.delegated(4, 2, List).is_err());
    assert_eq!(
        db.0.query_row("SELECT count(*) FROM identities", [], |row| row
            .get::<_, i64>(0))
            .unwrap(),
        0
    );
}

#[test]
fn ending_always_frees_the_active_slot_and_erasing_frees_archive_capacity() {
    let mut db = Store::memory();
    let g = db.create();
    db.add(2, &g);
    // Exercise the actual acceptance limits rather than changing them for tests.
    for _ in 0..128 {
        let dm = pair(&mut db, &g);
        db.act(1, EndDirect { id: dm.group }).unwrap();
    }
    assert_eq!(db.groups(1).len(), 1);
    let archive = db.groups(2).pop().unwrap();
    db.act(1, request(&g, 2)).unwrap();
    let accept = AcceptDirect {
        id: db.groups(1).pop().unwrap().id,
    };
    assert_eq!(db.act(2, accept.clone()), Err(GroupError::LimitReached));
    db.act(2, EraseArchive { id: archive.id }).unwrap();
    db.act(2, accept).unwrap();
    assert_eq!(db.groups(1).len(), 2);
    assert_eq!(db.groups(2).len(), 129);
}

#[test]
fn dm_recency_includes_own_and_read_posts_but_excludes_deletions() {
    let mut db = Store::memory();
    let g = db.create();
    db.add(2, &g);
    db.add(3, &g);
    let first = pair(&mut db, &g);
    let second = pair_with(&mut db, &g, 3);
    let newest = |db: &mut Store| {
        db.groups(1)
            .into_iter()
            .find(|g| {
                g.direct
                    .as_ref()
                    .is_some_and(|d| d.state == DirectState::Active)
            })
            .unwrap()
            .id
    };
    assert_eq!(newest(&mut db), second.group);
    let (posts, _) = page(db.act(2, first.post("one")).unwrap());
    db.act(1, first.mark(&posts[0].id)).unwrap();
    assert_eq!(newest(&mut db), first.group);
    let (sent, _) = page(db.act(1, second.post("two")).unwrap());
    assert_eq!(newest(&mut db), second.group);
    db.act(1, second.delete(&sent[0].id, 0)).unwrap();
    assert_eq!(newest(&mut db), first.group);
}
