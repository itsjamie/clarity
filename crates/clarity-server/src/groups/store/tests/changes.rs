use super::*;

impl Channel {
    pub(super) fn edit(&self, id: &str, revision: u32, body: &str) -> GroupCommand {
        EditMessage {
            group_id: self.group.clone(),
            channel_id: self.id.clone(),
            message_id: id.into(),
            revision,
            body: body.into(),
        }
    }
    pub(super) fn delete(&self, id: &str, revision: u32) -> GroupCommand {
        DeleteMessage {
            group_id: self.group.clone(),
            channel_id: self.id.clone(),
            message_id: id.into(),
            revision,
        }
    }
}

#[test]
fn linked_edits_survive_restart_and_stale_writes_cannot_replace_or_restore_text() {
    let path = std::env::temp_dir().join(format!("clarity-{}.sqlite", Uuid::new_v4()));
    let mut db = Store::open(&path).unwrap();
    let chat = Channel::create(&mut db);
    db.add(2, &chat.group);
    db.act(2, link(3)).unwrap();
    let post = chat.post("original");
    let (original, _) = page(db.act(2, post.clone()).unwrap());
    let id = &original[0].id;
    assert_eq!(original[0].revision, Some(0));
    let edit = chat.edit(id, 0, "corrected");
    let deletion = chat.delete(id, 0);
    for cmd in [edit.clone(), deletion.clone()] {
        assert_eq!(db.act(1, cmd), Err(GroupError::NotFound));
    }
    for invalid in ["", "  ", "abc\0def", &"🙂".repeat(769)] {
        assert_eq!(
            db.act(2, chat.edit(id, 0, invalid)),
            Err(GroupError::Invalid)
        );
    }
    assert_eq!(
        page(db.act(2, chat.edit(id, 0, "original")).unwrap()).0,
        original
    );
    let changed = db.delegated(3, 2, edit.clone()).unwrap();
    let (messages, _) = page(changed.clone());
    assert_eq!(messages[0].id, *id);
    assert_eq!(messages[0].sent_at, original[0].sent_at);
    assert_eq!(messages[0].author, identity(2));
    assert_eq!(messages[0].revision, Some(1));
    assert_eq!(messages[0].body, "corrected");
    drop(db);
    let mut db = Store::open(&path).unwrap();
    assert_eq!(db.act(2, edit.clone()).unwrap(), changed);
    assert_eq!(chat.unread(&mut db, 1), 1);
    for cmd in [post.clone(), deletion, chat.edit(id, 0, "stale")] {
        assert_eq!(db.act(2, cmd), Err(GroupError::Conflict));
    }
    let delete = chat.delete(id, 1);
    let removed = db.act(2, delete.clone()).unwrap();
    assert!(page(removed.clone()).0.is_empty());
    drop(db);
    let mut db = Store::open(&path).unwrap();
    assert_eq!(db.delegated(3, 2, delete).unwrap(), removed);
    assert_eq!(chat.unread(&mut db, 1), 0);
    assert_eq!(db.act(2, post), Err(GroupError::Conflict));
    assert_eq!(db.act(2, edit), Err(GroupError::NotFound));
    assert_eq!(db.act(1, chat.mark(id)), Err(GroupError::NotFound));
    assert_eq!(db.act(1, chat.history(None)).unwrap(), removed);
    assert_eq!(
        db.0.query_row(
            "SELECT body FROM channel_messages WHERE id=?1",
            [id],
            |row| row.get::<_, String>(0)
        )
        .unwrap(),
        "-"
    );
    db.configure_history(1).unwrap();
    db.act(2, chat.post("replacement")).unwrap();
    assert_eq!(db.act(2, chat.delete(id, 1)), Err(GroupError::NotFound));
    drop(db);
    std::fs::remove_file(path).unwrap();
}

#[test]
fn original_and_latest_device_blocks_filter_edits_and_revocation_stops_writes() {
    let mut db = Store::memory();
    let chat = Channel::create(&mut db);
    db.add(2, &chat.group);
    for n in [3, 4] {
        db.act(2, link(n)).unwrap();
    }
    let (items, _) = page(db.delegated(3, 2, chat.post("first")).unwrap());
    let id = &items[0].id;
    db.delegated(4, 2, chat.edit(id, 0, "edited")).unwrap();
    for n in [3, 4] {
        db.act(1, Block { code: identity(n) }).unwrap();
        assert_eq!(chat.unread(&mut db, 1), 0);
        assert!(page(db.act(1, chat.history(None)).unwrap()).0.is_empty());
        db.act(1, Unblock { code: identity(n) }).unwrap();
        assert_eq!(chat.unread(&mut db, 1), 1);
    }
    db.act(1, chat.mark(id)).unwrap();
    db.act(2, chat.edit(id, 1, "again")).unwrap();
    assert_eq!(chat.unread(&mut db, 1), 0);
    db.act(2, RevokeDevice { public_key: key(4) }).unwrap();
    db.act(
        1,
        Ban {
            group_id: chat.group.clone(),
            code: identity(2),
        },
    )
    .unwrap();
    for cmd in [chat.edit(id, 2, "late"), chat.delete(id, 2)] {
        assert_eq!(db.delegated(4, 2, cmd.clone()), Err(GroupError::Forbidden));
        assert_eq!(db.act(2, cmd), Err(GroupError::Forbidden));
    }
    assert_eq!(
        page(db.act(1, chat.history(None)).unwrap()).0[0].body,
        "again"
    );
}
