use super::*;

#[test]
fn upgrading_existing_members_preserves_their_offline_backlog() {
    let path = std::env::temp_dir().join(format!("clarity-{}.sqlite", Uuid::new_v4()));
    let mut db = Store::open(&path).unwrap();
    let chat = Channel::create(&mut db);
    db.add(2, &chat.group);
    let (messages, _) = page(db.act(1, chat.post("offline")).unwrap());
    // Restore the schema 7 tables and indexes while preserving the fixture data.
    db.0.execute_batch(UNDO_MEDIA).unwrap();
    db.0.execute_batch(UNDO_DEVICE_NAMES).unwrap();
    undo_emoji_reactions(&db.0);
    db.0.execute_batch(UNDO_PROFILES).unwrap();
    db.0.execute_batch(
        "DROP TRIGGER clear_attachment;
        DROP TABLE attachments;
        DROP TRIGGER clear_reactions;
        DROP TABLE reactions;
        ALTER TABLE channel_messages DROP COLUMN reply_revision;
        ALTER TABLE channel_messages DROP COLUMN reply_id;
        DROP TABLE mentions;
        DROP TRIGGER cancel_device_requests;
        DROP TRIGGER cancel_banned_requests;
        DROP TRIGGER cancel_blocked_requests;
        DROP TRIGGER prevent_direct_join;
        DROP VIEW direct_spaces;
        DROP TABLE direct_archives;
        DROP TABLE direct_requests;
        DROP TABLE direct_pairs;
        DROP TRIGGER initialize_reads;
        DROP TABLE channel_reads;
        DROP INDEX channel_history;
        ALTER TABLE channel_messages DROP COLUMN deleted;
        ALTER TABLE channel_messages DROP COLUMN editor;
        ALTER TABLE channel_messages DROP COLUMN revision;
        CREATE INDEX channel_history ON channel_messages(channel,sequence);
        PRAGMA user_version=7;",
    )
    .unwrap();
    drop(db);
    let mut db = Store::open(&path).unwrap();
    assert_eq!(chat.unread(&mut db, 1), 0);
    assert_eq!(chat.unread(&mut db, 2), 1);
    db.act(2, chat.mark(&messages[0].id)).unwrap();
    assert_eq!(chat.unread(&mut db, 2), 0);
    drop(db);
    std::fs::remove_file(path).unwrap();
}

#[test]
fn linked_reads_only_advance_and_cannot_consume_later_posts() {
    let path = std::env::temp_dir().join(format!("clarity-{}.sqlite", Uuid::new_v4()));
    let mut db = Store::open(&path).unwrap();
    let chat = Channel::create(&mut db);
    db.add(2, &chat.group);
    db.act(2, link(3)).unwrap();
    let mut ids = vec![];
    for text in ["first", "second", "third"] {
        let (messages, _) = page(db.act(1, chat.post(text)).unwrap());
        ids.push(messages.last().unwrap().id.clone());
    }
    assert_eq!(chat.unread(&mut db, 1), 0);
    assert_eq!(chat.unread(&mut db, 2), 3);
    let (messages, _) = page(db.delegated(3, 2, chat.mark(&ids[1])).unwrap());
    assert_eq!(
        messages.iter().map(|m| m.unread).collect::<Vec<_>>(),
        [Some(false), Some(false), Some(true)]
    );
    db.act(2, chat.mark(&ids[0])).unwrap();
    assert_eq!(chat.unread(&mut db, 2), 1);
    drop(db);
    let mut db = Store::open(&path).unwrap();
    assert_eq!(chat.unread(&mut db, 2), 1);
    db.act(2, RevokeDevice { public_key: key(3) }).unwrap();
    assert_eq!(
        db.delegated(3, 2, chat.mark(&ids[2])),
        Err(GroupError::Forbidden)
    );
    db.act(2, chat.mark(&ids[2])).unwrap();
    assert_eq!(chat.unread(&mut db, 2), 0);
    drop(db);
    std::fs::remove_file(path).unwrap();
}

#[test]
fn hidden_cursors_never_reveal_or_advance_across_a_block() {
    let mut db = Store::memory();
    let chat = Channel::create(&mut db);
    db.add(2, &chat.group);
    db.act(1, link(3)).unwrap();
    db.act(2, link(4)).unwrap();
    let (items, _) = page(db.delegated(3, 1, chat.post("one")).unwrap());
    let id = &items[0].id;
    db.act(2, Block { code: identity(3) }).unwrap();
    assert_eq!(chat.unread(&mut db, 2), 0);
    for command in [chat.mark(id), chat.history(Some(id.clone()))] {
        assert_eq!(db.delegated(4, 2, command), Err(GroupError::NotFound));
    }
    db.act(2, Unblock { code: identity(3) }).unwrap();
    assert_eq!(chat.unread(&mut db, 2), 1);
    db.act(1, Block { code: identity(4) }).unwrap();
    assert_eq!(db.delegated(4, 2, chat.mark(id)), Err(GroupError::NotFound));
    let GroupReply::Snapshot { groups } = db.delegated(4, 2, List).unwrap() else {
        panic!()
    };
    assert!(
        groups[0]
            .channels
            .iter()
            .all(|c| c.unread.unwrap_or_default() == 0)
    );
    assert_eq!(chat.unread(&mut db, 2), 1);
    db.act(1, Block { code: identity(2) }).unwrap();
    assert_eq!(chat.unread(&mut db, 2), 0);
}

#[test]
fn unread_counts_are_bounded_by_retention_membership_and_channel() {
    let mut db = Store::memory();
    let chat = Channel::create(&mut db);
    db.add(2, &chat.group);
    let (items, _) = page(db.act(1, chat.post("old")).unwrap());
    let id = &items[0].id;
    let other = Channel::create(&mut db);
    assert_eq!(db.act(1, other.mark(id)), Err(GroupError::NotFound));
    for _ in 0..100 {
        db.act(1, chat.post("next")).unwrap();
    }
    assert_eq!(chat.unread(&mut db, 2), 100);
    db.configure_history(2).unwrap();
    assert_eq!(chat.unread(&mut db, 2), 2);
    assert_eq!(db.act(2, chat.mark(id)), Err(GroupError::NotFound));
    db.act(
        2,
        Leave {
            group_id: chat.group.clone(),
        },
    )
    .unwrap();
    assert_eq!(db.act(2, chat.mark(id)), Err(GroupError::Forbidden));
    db.add(2, &chat.group);
    assert_eq!(chat.unread(&mut db, 2), 0);
    db.act(1, chat.post("new")).unwrap();
    assert_eq!(chat.unread(&mut db, 2), 1);
    db.act(
        1,
        Delete {
            group_id: chat.group,
        },
    )
    .unwrap();
    assert!(!exists(&db.0, "SELECT 1 FROM channel_reads", []).unwrap());
}
