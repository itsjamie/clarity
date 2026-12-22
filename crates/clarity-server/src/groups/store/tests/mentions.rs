use super::*;
use clarity_protocol::NotificationMode::{self, *};

impl Channel {
    fn notify(&self, mode: NotificationMode) -> GroupCommand {
        SetNotifications {
            group_id: self.group.clone(),
            channel_id: self.id.clone(),
            mode,
        }
    }
    fn settings(&self, db: &mut Store, n: u8) -> (NotificationMode, u32, u32) {
        let c = db
            .groups(n)
            .into_iter()
            .flat_map(|g| g.channels)
            .find(|c| c.id == self.id)
            .unwrap();
        (
            c.notification_mode.unwrap(),
            c.unread.unwrap(),
            c.mentions.unwrap(),
        )
    }
}

#[test]
fn alert_revisions_follow_visible_unread_posts_even_when_badges_do_not_change() {
    let mut db = Store::memory();
    let chat = Channel::create(&mut db);
    db.add(2, &chat.group);
    db.act(2, link(3)).unwrap();
    let online = Online {
        alerts: Some(Default::default()),
        ..Default::default()
    };
    let snapshot = |db: &mut Store| {
        let reply = db
            .execute_as(&identity(3), &[3; 32], Some(&key(2)), List, 100, &online)
            .unwrap()
            .reply;
        let GroupReply::Snapshot { groups } = reply else {
            panic!()
        };
        let channel = groups
            .into_iter()
            .flat_map(|g| g.channels)
            .find(|c| c.id == chat.id)
            .unwrap();
        (channel.unread.unwrap(), channel.alert_revision)
    };
    assert_eq!(snapshot(&mut db), (0, Some(0)));
    db.act(1, chat.post("first")).unwrap();
    let first = page(db.act(2, chat.history(None)).unwrap()).0[0].id.clone();
    assert_eq!(snapshot(&mut db), (1, Some(1)));
    db.act(2, chat.mark(&first)).unwrap();
    db.act(1, chat.post("second")).unwrap();
    assert_eq!(snapshot(&mut db), (1, Some(2)));
    assert_eq!(snapshot(&mut db), (1, Some(2)));
    for _ in 0..100 {
        db.act(1, chat.post("post")).unwrap();
    }
    assert_eq!(snapshot(&mut db), (100, Some(3)));
    db.act(1, chat.post("after cap")).unwrap();
    assert_eq!(snapshot(&mut db), (100, Some(4)));
    let latest = page(db.act(2, chat.history(None)).unwrap())
        .0
        .pop()
        .unwrap();
    db.act(1, chat.delete(&latest.id, 0)).unwrap();
    assert_eq!(snapshot(&mut db), (100, Some(4)));
    assert!(
        db.groups(2)
            .iter()
            .flat_map(|g| &g.channels)
            .all(|c| c.alert_revision.is_none())
    );
    db.act(2, chat.notify(Mentions)).unwrap();
    assert_eq!(snapshot(&mut db), (100, Some(0)));
    db.act(1, chat.post("ordinary")).unwrap();
    assert_eq!(snapshot(&mut db), (100, Some(0)));
    db.act(1, chat.post(&format!("@{}", identity(2)))).unwrap();
    assert_eq!(snapshot(&mut db), (100, Some(1)));
    db.act(2, chat.notify(Muted)).unwrap();
    assert_eq!(snapshot(&mut db), (100, None));
    db.act(2, chat.notify(All)).unwrap();
    assert_eq!(snapshot(&mut db), (100, Some(0)));
    db.act(1, Block { code: identity(3) }).unwrap();
    db.act(1, chat.post("hidden")).unwrap();
    assert_eq!(snapshot(&mut db), (0, Some(0)));
}

#[test]
fn mentions_follow_visibility_edits_deletion_and_membership() {
    let mut db = Store::memory();
    let chat = Channel::create(&mut db);
    db.add(2, &chat.group);
    db.act(1, link(3)).unwrap();
    let peer = identity(2);
    let mixed = format!(
        "Hello (@{}), @{peer}! @{} @{}",
        peer.to_lowercase(),
        identity(1),
        identity(4)
    );
    let post = chat.post(&mixed);
    let (sent, _) = page(db.delegated(3, 1, post.clone()).unwrap());
    assert_eq!(sent[0].mentioned, Some(false));
    db.act(1, post).unwrap();
    let id = &sent[0].id;
    assert_eq!(chat.settings(&mut db, 2), (All, 1, 1));
    assert_eq!(
        page(db.act(2, chat.history(None)).unwrap()).0[0].mentioned,
        Some(true)
    );
    db.add(4, &chat.group);
    assert_eq!(
        page(db.act(4, chat.history(None)).unwrap()).0[0].mentioned,
        Some(false)
    );
    db.act(2, Block { code: identity(3) }).unwrap();
    assert_eq!(chat.settings(&mut db, 2), (All, 0, 0));
    db.act(2, Unblock { code: identity(3) }).unwrap();
    db.act(1, chat.edit(id, 0, "removed")).unwrap();
    assert_eq!(chat.settings(&mut db, 2), (All, 1, 0));
    db.act(1, chat.edit(id, 1, &mixed)).unwrap();
    assert_eq!(chat.settings(&mut db, 2), (All, 1, 1));
    db.act(1, chat.delete(id, 2)).unwrap();
    assert_eq!(chat.settings(&mut db, 2), (All, 0, 0));
    assert_eq!(
        db.0.query_row("SELECT count(*) FROM mentions", [], |r| r.get::<_, u32>(0))
            .unwrap(),
        0
    );
    db.act(1, chat.post(&mixed)).unwrap();
    db.act(2, chat.notify(Muted)).unwrap();
    db.act(
        2,
        Leave {
            group_id: chat.group.clone(),
        },
    )
    .unwrap();
    db.add(2, &chat.group);
    assert_eq!(chat.settings(&mut db, 2), (All, 0, 0));
    assert_eq!(
        page(db.act(2, chat.history(None)).unwrap()).0[0].mentioned,
        Some(false)
    );
}

#[test]
fn preferences_and_unread_positions_are_independent_across_linked_devices_and_restart() {
    let path = std::env::temp_dir().join(format!("clarity-{}.sqlite", Uuid::new_v4()));
    let mut db = Store::open(&path).unwrap();
    let chat = Channel::create(&mut db);
    db.add(2, &chat.group);
    db.act(2, link(3)).unwrap();
    assert_eq!(db.act(4, chat.notify(Muted)), Err(GroupError::Forbidden));
    db.delegated(3, 2, chat.notify(Mentions)).unwrap();
    let message = format!("@{}", identity(2));
    let (sent, _) = page(db.act(1, chat.post(&message)).unwrap());
    assert_eq!(chat.settings(&mut db, 1), (All, 0, 0));
    assert_eq!(chat.settings(&mut db, 2), (Mentions, 1, 1));
    db.act(2, chat.mark(&sent[0].id)).unwrap();
    db.act(2, chat.notify(Muted)).unwrap();
    drop(db);
    let mut db = Store::open(&path).unwrap();
    assert_eq!(chat.settings(&mut db, 2), (Muted, 0, 0));
    db.act(1, chat.post(&message)).unwrap();
    db.delegated(3, 2, chat.notify(All)).unwrap();
    assert_eq!(chat.settings(&mut db, 2), (All, 1, 1));
    db.act(2, RevokeDevice { public_key: key(3) }).unwrap();
    assert_eq!(
        db.delegated(3, 2, chat.notify(Muted)),
        Err(GroupError::Forbidden)
    );
    let voice = db.groups(1)[0]
        .channels
        .iter()
        .find(|c| c.kind == ChannelKind::Voice)
        .unwrap()
        .clone();
    assert!(voice.notification_mode.is_none() && voice.mentions.is_none());
    assert_eq!(
        db.act(
            1,
            SetNotifications {
                group_id: chat.group,
                channel_id: voice.id,
                mode: Muted
            }
        ),
        Err(GroupError::NotFound)
    );
    drop(db);
    std::fs::remove_file(path).unwrap();
}

#[test]
fn standalone_tokens_only_and_mention_count_is_independent_of_unread_cap() {
    let mut db = Store::memory();
    let chat = Channel::create(&mut db);
    db.add(2, &chat.group);
    let who = identity(2);
    db.act(
        1,
        chat.post(&format!(
            "a@{who} @@{who} @{who}abc /@{who} @{who}_ @everyone @{}",
            &who[4..]
        )),
    )
    .unwrap();
    assert_eq!(chat.settings(&mut db, 2), (All, 1, 0));
    for _ in 0..100 {
        db.act(1, chat.post("hello")).unwrap();
    }
    db.act(1, chat.post(&format!("@{who}"))).unwrap();
    assert_eq!(chat.settings(&mut db, 2), (All, 100, 1));
    db.configure_history(1).unwrap();
    db.act(1, chat.post("newer")).unwrap();
    assert_eq!(chat.settings(&mut db, 2), (All, 1, 0));
}
