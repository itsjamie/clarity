use super::*;
#[path = "changes.rs"]
mod changes;
#[path = "direct.rs"]
mod direct;
#[path = "mentions.rs"]
mod mentions;
#[path = "read_positions.rs"]
mod read_positions;
use clarity_protocol::ChannelMessage;

struct Channel {
    group: String,
    id: String,
}
impl Channel {
    fn create(db: &mut Store) -> Self {
        let group = db.create();
        let id = db
            .groups(1)
            .pop()
            .unwrap()
            .channels
            .into_iter()
            .find(|c| c.kind == ChannelKind::Text)
            .unwrap()
            .id;
        Self { group, id }
    }
    fn history(&self, before: Option<String>) -> GroupCommand {
        History {
            group_id: self.group.clone(),
            channel_id: self.id.clone(),
            before,
        }
    }
    fn mark(&self, id: &str) -> GroupCommand {
        MarkRead {
            group_id: self.group.clone(),
            channel_id: self.id.clone(),
            through: id.into(),
        }
    }
    fn unread(&self, db: &mut Store, n: u8) -> u32 {
        db.groups(n)
            .into_iter()
            .find(|g| g.id == self.group)
            .unwrap()
            .channels
            .into_iter()
            .find(|c| c.id == self.id)
            .unwrap()
            .unread
            .unwrap()
    }
    fn post(&self, body: &str) -> GroupCommand {
        PostMessage {
            reply_to: None,
            group_id: self.group.clone(),
            channel_id: self.id.clone(),
            nonce: Uuid::new_v4().to_string(),
            body: body.into(),
        }
    }
}

fn page(reply: GroupReply) -> (Vec<ChannelMessage>, bool) {
    let GroupReply::Messages {
        messages,
        has_older,
        ..
    } = reply
    else {
        panic!("expected page")
    };
    (messages, has_older)
}

#[test]
fn lost_ack_retries_on_another_device_after_restart_and_rejects_changed_text() {
    let path = std::env::temp_dir().join(format!("clarity-{}.sqlite", Uuid::new_v4()));
    let mut db = Store::open(&path).unwrap();
    let chat = Channel::create(&mut db);
    db.add(2, &chat.group);
    db.act(1, link(3)).unwrap();
    let mut send = chat.post("one\nprivate message");
    let first = db.act(1, send.clone()).unwrap();
    let GroupReply::Messages {
        ack: Some(ref ack),
        ref messages,
        ..
    } = first
    else {
        panic!()
    };
    assert!(matches!(&send,PostMessage{nonce,..} if nonce==ack));
    assert_eq!(messages[0].author, identity(1));
    assert!(!format!("{messages:?}").contains("private"));
    drop(db);
    let mut db = Store::open(&path).unwrap();
    assert_eq!(db.delegated(3, 1, send.clone()).unwrap(), first);
    if let PostMessage { body, .. } = &mut send {
        body.push('!');
    }
    assert_eq!(db.act(1, send), Err(GroupError::Conflict));
    assert_eq!(messages[0].unread, Some(false));
    let mut expected = messages.clone();
    expected[0].unread = Some(true);
    assert_eq!(page(db.act(2, chat.history(None)).unwrap()).0, expected);
    db.add(4, &chat.group);
    assert_eq!(page(db.act(4, chat.history(None)).unwrap()).0, *messages);
    drop(db);
    std::fs::remove_file(path).unwrap();
}

#[test]
fn manual_retry_after_pruning_is_a_new_unread_post() {
    let mut db = Store::memory();
    db.configure_history(1).unwrap();
    let chat = Channel::create(&mut db);
    db.add(2, &chat.group);
    let send = chat.post("older");
    let (original, _) = page(db.act(1, send.clone()).unwrap());
    db.act(2, chat.mark(&original[0].id)).unwrap();
    db.act(2, chat.post("newer")).unwrap();
    assert_eq!(chat.unread(&mut db, 2), 0);
    let (retried, _) = page(db.act(1, send.clone()).unwrap());
    assert_ne!(retried[0].id, original[0].id);
    assert_eq!(retried[0].body, original[0].body);
    assert_eq!(page(db.act(1, send).unwrap()).0, retried);
    assert_eq!(chat.unread(&mut db, 2), 1);
}

#[test]
fn equal_timestamps_paginate_without_overlap_and_retention_invalidates_old_cursors() {
    let mut db = Store::memory();
    let chat = Channel::create(&mut db);
    for i in 0..32 {
        db.act(1, chat.post(&i.to_string())).unwrap();
    }
    let (latest, older) = page(db.act(1, chat.history(None)).unwrap());
    assert!(older);
    assert_eq!(latest.len(), 30);
    assert_eq!(latest[0].body, "2");
    assert_eq!(latest[29].body, "31");
    let cursor = chat.history(Some(latest[0].id.clone()));
    let (first, older) = page(db.act(1, cursor.clone()).unwrap());
    assert!(!older);
    assert_eq!(first.len(), 2);
    assert_eq!(first[1].body, "1");
    assert!(db.configure_history(0).is_err());
    assert!(db.configure_history(10001).is_err());
    db.configure_history(2).unwrap();
    assert_eq!(db.act(1, cursor), Err(GroupError::NotFound));
    let (last, older) = page(db.act(1, chat.post("32")).unwrap());
    assert!(!older);
    assert_eq!(last.len(), 2);
    assert_eq!(last[0], latest[29]);
    assert_eq!(last[1].body, "32");
}

#[test]
fn channel_access_is_checked_on_reads_posts_and_retries_including_banned_signers() {
    let mut db = Store::memory();
    let chat = Channel::create(&mut db);
    let post = chat.post("retained");
    let read = chat.history(None);
    for command in [post.clone(), read.clone()] {
        assert_eq!(db.act(2, command), Err(GroupError::Forbidden));
    }
    db.add(2, &chat.group);
    db.add(3, &chat.group);
    db.act(2, link(3)).unwrap();
    db.delegated(3, 2, post.clone()).unwrap();
    db.act(
        1,
        Ban {
            group_id: chat.group.clone(),
            code: identity(3),
        },
    )
    .unwrap();
    for command in [post.clone(), read.clone()] {
        assert_eq!(db.delegated(3, 2, command), Err(GroupError::Forbidden));
    }
    db.act(
        1,
        Kick {
            group_id: chat.group.clone(),
            code: identity(2),
        },
    )
    .unwrap();
    for command in [post, read.clone()] {
        assert_eq!(db.act(2, command), Err(GroupError::Forbidden));
    }
    assert_eq!(page(db.act(1, read.clone()).unwrap()).0.len(), 1);
    assert!(
        exists(
            &db.0,
            "SELECT 1 FROM identities WHERE code=?1",
            [identity(2)]
        )
        .unwrap()
    );
    db.act(
        1,
        DeleteChannel {
            group_id: chat.group,
            channel_id: chat.id,
        },
    )
    .unwrap();
    assert_eq!(db.act(1, read), Err(GroupError::NotFound));
    assert!(!exists(&db.0, "SELECT 1 FROM channel_messages", []).unwrap());
    assert!(
        !exists(
            &db.0,
            "SELECT 1 FROM identities WHERE code=?1",
            [identity(2)]
        )
        .unwrap()
    );
}

#[test]
fn block_filters_both_signers_and_accounts_before_paging_without_preventing_shared_posts() {
    let mut db = Store::memory();
    let chat = Channel::create(&mut db);
    db.add(2, &chat.group);
    db.act(1, link(3)).unwrap();
    db.act(2, link(4)).unwrap();
    db.delegated(4, 2, chat.post("reader")).unwrap();
    db.act(2, Block { code: identity(3) }).unwrap();
    for _ in 0..31 {
        let (messages, _) = page(db.delegated(3, 1, chat.post("hidden")).unwrap());
        assert!(messages.iter().all(|m| m.author == identity(1)));
    }
    let (messages, older) = page(db.delegated(4, 2, chat.history(None)).unwrap());
    assert_eq!(messages.len(), 1);
    assert_eq!(messages[0].body, "reader");
    assert!(!older);
    db.act(2, Unblock { code: identity(3) }).unwrap();
    assert!(page(db.delegated(4, 2, chat.history(None)).unwrap()).1);
    db.act(1, Block { code: identity(4) }).unwrap();
    assert_eq!(
        page(db.delegated(4, 2, chat.history(None)).unwrap()).0,
        messages
    );
}

#[test]
fn invalid_body_nonce_voice_and_cross_group_channel_are_rejected() {
    let mut db = Store::memory();
    let chat = Channel::create(&mut db);
    for body in [" ", "\t\n", "a\0b", "a\rb", &"a".repeat(1501)] {
        assert_eq!(db.act(1, chat.post(body)), Err(GroupError::Invalid));
    }
    let mut bad = chat.post("text");
    if let PostMessage { nonce, .. } = &mut bad {
        nonce.clear();
    }
    assert_eq!(db.act(1, bad), Err(GroupError::Invalid));
    let voice = Channel {
        group: chat.group.clone(),
        id: db.groups(1)[0]
            .channels
            .iter()
            .find(|c| c.kind == ChannelKind::Voice)
            .unwrap()
            .id
            .clone(),
    };
    let cross = Channel {
        group: db.create(),
        id: chat.id,
    };
    for c in [voice, cross] {
        assert_eq!(db.act(1, c.history(None)), Err(GroupError::NotFound));
        assert_eq!(db.act(1, c.post("text")), Err(GroupError::NotFound));
    }
}

#[test]
fn search_pages_only_live_visible_literal_matches_without_marking_read() {
    let mut db = Store::memory();
    let chat = Channel::create(&mut db);
    db.add(2, &chat.group);
    let search = |q: &str, before| SearchMessages {
        group_id: chat.group.clone(),
        channel_id: chat.id.clone(),
        query: q.into(),
        before,
    };
    for bad in ["  ", "bad\0term", &"a".repeat(129)] {
        assert_eq!(db.act(1, search(bad, None)), Err(GroupError::Invalid));
    }
    for n in 0..31 {
        db.act(1, chat.post(&format!("Match%_ {n}"))).unwrap();
    }
    db.act(1, chat.post("MatchXY")).unwrap();
    let find = || search(" match%_ ", None);
    assert!(!format!("{:?}", find()).contains("match"));
    assert!(db.act(3, find()).is_err());
    let (first, more) = page(db.act(2, find()).unwrap());
    assert!(more);
    assert_eq!(first.len(), 30);
    assert_eq!(first[0].body, "Match%_ 1");
    let older = || search("MATCH%_", Some(first[0].id.clone()));
    let (last, more) = page(db.act(2, older()).unwrap());
    assert!(!more);
    assert_eq!(last.len(), 1);
    assert_eq!(last[0].body, "Match%_ 0");
    assert_eq!(chat.unread(&mut db, 2), 32);
    db.act(1, chat.edit(&first[1].id, 0, "replaced")).unwrap();
    db.act(1, chat.delete(&first[2].id, 0)).unwrap();
    assert_eq!(page(db.act(2, find()).unwrap()).0.len(), 29);
    db.act(1, Block { code: identity(2) }).unwrap();
    assert!(page(db.act(2, find()).unwrap()).0.is_empty());
    assert!(db.act(2, older()).is_err());
}

#[test]
fn replies_recheck_visibility_revision_and_nonce_without_copying_hidden_text() {
    use clarity_protocol::{ReplyPreview, ReplyTarget};
    let mut db = Store::memory();
    let chat = Channel::create(&mut db);
    db.add(2, &chat.group);
    db.add(3, &chat.group);
    let original = page(db.act(1, chat.post("private\nline")).unwrap())
        .0
        .remove(0);
    let response = |channel: &Channel, revision| {
        let mut send = channel.post("answer");
        if let PostMessage { reply_to, .. } = &mut send {
            *reply_to = Some(ReplyTarget {
                id: original.id.clone(),
                revision,
            });
        }
        send
    };
    let other = Channel::create(&mut db);
    assert_eq!(db.act(1, response(&other, 0)), Err(GroupError::NotFound));
    let send = response(&chat, 0);
    let result = db.act(2, send.clone()).unwrap();
    assert!(
        matches!(&page(result.clone()).0[1].reply,Some(ReplyPreview::Visible{author,excerpt}) if *author==identity(1) && excerpt=="private line")
    );
    let mut changed = send.clone();
    if let PostMessage { reply_to, .. } = &mut changed {
        *reply_to = None;
    }
    assert_eq!(db.act(2, changed), Err(GroupError::Conflict));
    db.act(1, Block { code: identity(3) }).unwrap();
    assert_eq!(db.act(3, response(&chat, 0)), Err(GroupError::NotFound));
    let hidden = page(db.act(3, chat.history(None)).unwrap()).0;
    assert_eq!(hidden.len(), 1);
    assert!(matches!(hidden[0].reply, Some(ReplyPreview::Unavailable)));
    assert!(
        !serde_json::to_string(&hidden)
            .unwrap()
            .contains(&original.id)
    );
    db.act(1, chat.edit(&original.id, 0, "changed")).unwrap();
    assert_eq!(db.act(2, response(&chat, 0)), Err(GroupError::NotFound));
    let again = page(db.act(2, send.clone()).unwrap()).0;
    assert_eq!(again.len(), 2);
    assert!(matches!(again[1].reply, Some(ReplyPreview::Unavailable)));
    db.act(2, response(&chat, 1)).unwrap();
    db.act(1, chat.delete(&original.id, 1)).unwrap();
    let remaining = page(db.act(2, send).unwrap()).0;
    assert_eq!(remaining.len(), 2);
    assert!(
        remaining
            .iter()
            .all(|m| matches!(m.reply, Some(ReplyPreview::Unavailable)))
    );
}

#[test]
fn upgrading_v12_and_pruning_a_reply_target_do_not_retain_its_text() {
    let path = std::env::temp_dir().join(format!("clarity-{}.sqlite", Uuid::new_v4()));
    let mut db = Store::open(&path).unwrap();
    let chat = Channel::create(&mut db);
    let original = page(db.act(1, chat.post(&"\u{1f3ae}".repeat(121))).unwrap())
        .0
        .remove(0);
    db.0.execute_batch(
        "ALTER TABLE channel_messages DROP COLUMN reply_revision;
        ALTER TABLE channel_messages DROP COLUMN reply_id;
        PRAGMA user_version=12;",
    )
    .unwrap();
    drop(db);
    let mut db = Store::open(&path).unwrap();
    assert_eq!(page(db.act(1, chat.history(None)).unwrap()).0[0], original);
    let mut reply = chat.post("reply");
    if let PostMessage { reply_to, .. } = &mut reply {
        *reply_to = Some(clarity_protocol::ReplyTarget {
            id: original.id,
            revision: 0,
        });
    }
    let sent = page(db.act(1, reply.clone()).unwrap()).0;
    assert!(
        matches!(&sent[1].reply,Some(clarity_protocol::ReplyPreview::Visible{excerpt,..}) if excerpt==&format!("{}\u{2026}","\u{1f3ae}".repeat(120)))
    );
    db.configure_history(1).unwrap();
    let after = page(db.act(1, reply).unwrap()).0;
    assert_eq!(after.len(), 1);
    assert!(matches!(
        after[0].reply,
        Some(clarity_protocol::ReplyPreview::Unavailable)
    ));
    drop(db);
    std::fs::remove_file(path).unwrap();
}
