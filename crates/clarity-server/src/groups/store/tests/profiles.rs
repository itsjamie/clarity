use super::*;
use clarity_protocol::{DirectConversation, DirectState, SharedName};

fn called(name: &str) -> GroupCommand {
    SetProfile { name: name.into() }
}

fn shared(n: u8, name: &str) -> SharedName {
    SharedName {
        code: identity(n),
        name: name.into(),
    }
}

fn kick(group: &str, n: u8) -> GroupCommand {
    Kick {
        group_id: group.into(),
        code: identity(n),
    }
}

fn ban(group: &str, n: u8) -> GroupCommand {
    Ban {
        group_id: group.into(),
        code: identity(n),
    }
}

fn leave(group: &str) -> GroupCommand {
    Leave {
        group_id: group.into(),
    }
}

impl Store {
    /// The name `reader` sees for `n` in a group, or `None` without an entry.
    fn name_in(&mut self, reader: u8, group: &str, n: u8) -> Option<String> {
        let groups = self.groups(reader);
        let group = groups.iter().find(|g| g.id == group)?;
        let member = group.members.iter().find(|m| m.code == identity(n))?;
        Some(member.name.clone().expect("this server knows names"))
    }

    fn blocked_names(&mut self, n: u8) -> Vec<SharedName> {
        let GroupReply::Blocks { names, .. } = self.act(n, ListBlocks).unwrap() else {
            panic!()
        };
        names.unwrap()
    }

    fn direct_with(&mut self, reader: u8, state: DirectState) -> DirectConversation {
        self.groups(reader)
            .into_iter()
            .filter_map(|g| g.direct)
            .find(|d| d.state == state)
            .unwrap()
    }
}

#[test]
fn everyone_in_the_group_sees_the_name_until_an_empty_one_clears_it() {
    let mut db = Store::memory();
    let group = db.create();
    db.add(2, &group);
    assert_eq!(db.name_in(1, &group, 2).unwrap(), "");
    let GroupReply::Snapshot { groups } = db.act(2, called("  Mara \u{a0} Q ")).unwrap() else {
        panic!("a rename answers with the caller's groups")
    };
    assert_eq!(groups, db.groups(2));
    for reader in [1, 2] {
        assert_eq!(db.name_in(reader, &group, 2).unwrap(), "Mara Q");
        assert_eq!(db.name_in(reader, &group, 1).unwrap(), "");
    }
    // The limit counts characters, not bytes.
    let longest = "\u{1f3ae}".repeat(40);
    db.act(2, called(&longest)).unwrap();
    assert_eq!(db.name_in(1, &group, 2).unwrap(), longest);
    db.act(2, called("  ")).unwrap();
    assert_eq!(db.name_in(1, &group, 2).unwrap(), "");
    assert!(!exists(&db.0, "SELECT 1 FROM profiles", []).unwrap());
}

#[test]
fn a_refused_name_leaves_the_previous_one() {
    let mut db = Store::memory();
    let group = db.create();
    db.act(1, called("Mara")).unwrap();
    for name in [
        "x".repeat(41),
        "a\nb".into(),
        "a\u{202e}b".into(),
        "a\u{200b}b".into(),
        "a\u{2028}b".into(),
        "\u{3164}".into(),
        identity(2),
    ] {
        assert_eq!(db.act(1, called(&name)), Err(GroupError::Invalid), "{name}");
    }
    assert_eq!(db.name_in(1, &group, 1).unwrap(), "Mara");
}

#[test]
fn a_name_needs_a_membership_but_clearing_one_does_not() {
    let mut db = Store::memory();
    assert_eq!(db.act(1, called("Mara")), Err(GroupError::Forbidden));
    assert_eq!(
        db.act(1, called("")),
        Ok(GroupReply::Snapshot { groups: vec![] })
    );
    // Neither attempt may leave an identity behind.
    assert!(!exists(&db.0, "SELECT 1 FROM identities", []).unwrap());
}

#[test]
fn only_current_devices_of_the_account_set_its_name() {
    let mut db = Store::memory();
    let group = db.create();
    db.add(2, &group);
    db.add(3, &group);
    db.act(2, link(3)).unwrap();
    db.delegated(3, 2, called("Mara")).unwrap();
    // The same key without the selected account names only itself.
    db.act(3, called("Laptop")).unwrap();
    assert_eq!(db.name_in(1, &group, 2).unwrap(), "Mara");
    assert_eq!(db.name_in(1, &group, 3).unwrap(), "Laptop");
    assert_eq!(
        db.delegated(1, 2, called("Owned")),
        Err(GroupError::Forbidden)
    );
    db.act(2, RevokeDevice { public_key: key(3) }).unwrap();
    assert_eq!(
        db.delegated(3, 2, called("Owned")),
        Err(GroupError::Forbidden)
    );
    assert_eq!(db.name_in(1, &group, 2).unwrap(), "Mara");
}

#[test]
fn a_recovered_account_keeps_its_name_and_only_the_new_key_changes_it() {
    let mut db = Store::memory();
    let group = db.create();
    db.add(2, &group);
    db.act(2, called("Mara")).unwrap();
    let GroupReply::RecoveryIssued { token } = db.act(2, IssueRecovery).unwrap() else {
        panic!()
    };
    db.act(4, Recover { token }).unwrap();
    assert_eq!(db.name_in(1, &group, 2).unwrap(), "Mara");
    assert_eq!(db.act(2, called("Thief")), Err(GroupError::Forbidden));
    db.delegated(4, 2, called("Mara again")).unwrap();
    assert_eq!(db.name_in(1, &group, 2).unwrap(), "Mara again");
}

#[test]
fn a_name_reaches_only_shared_groups_and_ends_with_the_last_membership() {
    let mut db = Store::memory();
    let first = db.create();
    let second = db.create();
    db.add(2, &first);
    db.add(2, &second);
    db.add(3, &second);
    db.act(2, called("Mara")).unwrap();
    let outsider = serde_json::to_string(&db.groups(4)).unwrap();
    assert!(!outsider.contains("Mara"));
    db.act(2, leave(&second)).unwrap();
    let former = serde_json::to_string(&db.groups(3)).unwrap();
    assert!(!former.contains("Mara") && !former.contains(&identity(2)));
    assert_eq!(db.name_in(1, &first, 2).unwrap(), "Mara");
    // The old message keeps the identity, but not the name.
    let chat = db.groups(1).remove(0).channels.remove(0).id;
    db.act(
        2,
        PostMessage {
            group_id: first.clone(),
            channel_id: chat,
            nonce: Uuid::new_v4().to_string(),
            body: "hello".into(),
            reply_to: None,
        },
    )
    .unwrap();
    db.act(1, kick(&first, 2)).unwrap();
    assert!(
        exists(
            &db.0,
            "SELECT 1 FROM identities WHERE code=?1",
            [identity(2)]
        )
        .unwrap()
    );
    assert!(!exists(&db.0, "SELECT 1 FROM profiles", []).unwrap());
    db.add(2, &first);
    assert_eq!(db.name_in(1, &first, 2).unwrap(), "");
}

#[test]
fn deleting_a_group_forgets_the_names_of_members_who_have_no_other() {
    let mut db = Store::memory();
    let group = db.create();
    let other = db.create();
    db.add(2, &group);
    db.add(3, &group);
    db.add(3, &other);
    db.act(2, called("Mara")).unwrap();
    db.act(3, called("Dan")).unwrap();
    db.act(1, Delete { group_id: group }).unwrap();
    let kept = rows(&db.0, "SELECT account,name FROM profiles", [], |r| {
        Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
    });
    assert_eq!(kept.unwrap(), [(identity(3), "Dan".into())]);
}

#[test]
fn a_ban_keeps_the_name_it_was_made_with_for_managers_only() {
    let mut db = Store::memory();
    let group = db.create();
    let other = db.create();
    for n in [2, 3, 4] {
        db.add(n, &group);
    }
    db.add(2, &other);
    db.act(2, called("Mara")).unwrap();
    db.act(1, ban(&group, 2)).unwrap();
    db.act(1, ban(&group, 4)).unwrap();
    db.act(2, called("Someone else")).unwrap();
    let groups = db.groups(1);
    let managed = groups.iter().find(|g| g.id == group).unwrap();
    let mut codes = vec![identity(2), identity(4)];
    codes.sort();
    assert_eq!(managed.bans, codes);
    // The person without a name is listed by code only.
    assert_eq!(managed.ban_names, Some(vec![shared(2, "Mara")]));
    let member = db.groups(3).remove(0);
    assert_eq!((member.bans, member.ban_names), (vec![], None));
    db.act(2, called("")).unwrap();
    let groups = db.groups(1);
    let managed = groups.iter().find(|g| g.id == group).unwrap();
    assert_eq!((&managed.bans, &managed.ban_names), (&codes, &Some(vec![])));
}

#[test]
fn a_block_keeps_a_name_the_blocker_can_see() {
    let mut db = Store::memory();
    let group = db.create();
    db.add(2, &group);
    db.act(2, called("Mara")).unwrap();
    let reply = db.act(1, Block { code: identity(2) }).unwrap();
    assert_eq!(
        reply,
        GroupReply::Blocks {
            codes: vec![identity(2)],
            names: Some(vec![shared(2, "Mara")]),
        }
    );
    // Hiding the name from the roster would tell others about the block.
    assert_eq!(db.name_in(1, &group, 2).unwrap(), "Mara");
    assert_eq!(db.name_in(2, &group, 1).unwrap(), "");
    db.act(2, leave(&group)).unwrap();
    assert_eq!(db.blocked_names(1), [shared(2, "Mara")]);
    db.act(2, called("")).unwrap();
    assert_eq!(db.blocked_names(1), []);
    assert_eq!(db.blocks().unwrap(), [(identity(1), identity(2))]);
}

#[test]
fn blocking_a_code_does_not_reveal_the_name_of_a_stranger() {
    let mut db = Store::memory();
    let shared_group = db.create();
    let private = db.create();
    db.add(2, &shared_group);
    db.add(3, &private);
    db.act(3, called("Mara")).unwrap();
    db.act(2, Block { code: identity(3) }).unwrap();
    assert_eq!(db.blocked_names(2), []);
    // The same holds for a linked device that is banned from the only group
    // it could have learned the name from.
    db.add(4, &private);
    db.add(4, &shared_group);
    db.act(4, link(2)).unwrap();
    db.add(2, &private);
    db.act(1, ban(&private, 2)).unwrap();
    db.delegated(2, 4, Block { code: identity(3) }).unwrap();
    assert_eq!(db.blocked_names(4), []);
    db.act(4, Unblock { code: identity(3) }).unwrap();
    db.act(4, Block { code: identity(3) }).unwrap();
    assert_eq!(db.blocked_names(4), [shared(3, "Mara")]);
}

#[test]
fn someone_who_was_blocked_cannot_follow_a_name_through_a_hidden_dm() {
    let mut db = Store::memory();
    let group = db.create();
    db.add(2, &group);
    db.act(2, called("Mara")).unwrap();
    super::direct::pair(&mut db, &group);
    db.act(2, leave(&group)).unwrap();
    assert_eq!(db.direct_with(1, DirectState::Active).name.unwrap(), "Mara");
    db.act(2, Block { code: identity(1) }).unwrap();
    db.act(2, called("New name")).unwrap();
    db.act(1, Block { code: identity(2) }).unwrap();
    assert_eq!(db.blocked_names(1), []);
}

#[test]
fn a_dm_shows_the_live_name_and_its_archive_the_last_one() {
    let mut db = Store::memory();
    let group = db.create();
    db.add(2, &group);
    db.act(1, called("Ana")).unwrap();
    db.act(2, called("Mara")).unwrap();
    db.act(
        1,
        RequestDirect {
            group_id: group.clone(),
            code: identity(2),
        },
    )
    .unwrap();
    let sent = db.direct_with(1, DirectState::Outgoing);
    let received = db.direct_with(2, DirectState::Incoming);
    assert_eq!(
        (sent.name, received.name),
        (Some("Mara".into()), Some("Ana".into()))
    );
    let id = db
        .groups(2)
        .into_iter()
        .find(|g| g.direct.is_some())
        .unwrap()
        .id;
    db.act(2, AcceptDirect { id: id.clone() }).unwrap();
    db.act(2, called("Mara Q")).unwrap();
    let active = db.direct_with(1, DirectState::Active);
    assert_eq!(
        (active.peer, active.name.unwrap()),
        (identity(2), "Mara Q".into())
    );
    db.act(2, EndDirect { id }).unwrap();
    db.act(2, called("Later")).unwrap();
    assert_eq!(db.name_in(1, &group, 2).unwrap(), "Later");
    let archived = |db: &mut Store| db.direct_with(1, DirectState::Archived).name.unwrap();
    assert_eq!(archived(&mut db), "Mara Q");
    // A block from the archive alone keeps the name shown there.
    db.act(2, leave(&group)).unwrap();
    db.act(1, Block { code: identity(2) }).unwrap();
    assert_eq!(db.blocked_names(1), [shared(2, "Mara Q")]);
    db.act(1, Unblock { code: identity(2) }).unwrap();
    // The person is in nothing now, but can still take the name back.
    db.act(2, called("")).unwrap();
    assert_eq!(archived(&mut db), "");
}

pub(super) fn version(db: &Connection) -> usize {
    db.query_row("PRAGMA user_version", [], |r| r.get(0))
        .unwrap()
}

pub(super) fn schema(db: &Connection) -> Vec<String> {
    rows(
        db,
        "SELECT sql FROM sqlite_schema WHERE sql IS NOT NULL ORDER BY name",
        [],
        |r| r.get(0),
    )
    .unwrap()
}

/// A group, a ban, a block and an ended DM as schema 17 stored them.
fn write_v17(path: &Path) {
    let db = Connection::open(path).unwrap();
    db.execute_batch("PRAGMA foreign_keys=ON;").unwrap();
    for migration in &MIGRATIONS[..17] {
        db.execute_batch(migration).unwrap();
    }
    let tx = db.unchecked_transaction().unwrap();
    for n in 1..=3 {
        tx.execute(
            "INSERT INTO identities VALUES(?1,?2)",
            params![identity(n), [n; 32]],
        )
        .unwrap();
    }
    for query in [
        "INSERT INTO groups VALUES('group','Friends',?1),('dm','Direct messages',?1)",
        "INSERT INTO members(group_id,code) VALUES('group',?1),('group',?2),('dm',?1)",
        "INSERT INTO bans VALUES('group',?3)",
        "INSERT INTO blocks VALUES(?1,?3)",
        "INSERT INTO channels VALUES('chat','dm','messages','text')",
        "INSERT INTO direct_archives VALUES('dm',?1,?2,50)",
    ] {
        let mut statement = tx.prepare(query).unwrap();
        for index in 1..=statement.parameter_count() {
            statement
                .raw_bind_parameter(index, identity(index as u8))
                .unwrap();
        }
        statement.raw_execute().unwrap();
    }
    tx.commit().unwrap();
}

#[test]
fn a_v17_database_opens_with_everyone_unnamed_and_keeps_names_across_restarts() {
    let path = std::env::temp_dir().join(format!("clarity-{}.sqlite", Uuid::new_v4()));
    write_v17(&path);
    let mut db = Store::open(&path).unwrap();
    assert_eq!(version(&db.0), MIGRATIONS.len());
    let groups = db.groups(1);
    assert_eq!(groups[0].bans, [identity(3)]);
    assert_eq!(groups[0].ban_names, Some(vec![]));
    for n in [1, 2] {
        assert_eq!(db.name_in(1, "group", n).unwrap(), "");
    }
    let archived = db.direct_with(1, DirectState::Archived);
    assert_eq!(
        (archived.name.unwrap(), archived.ended_at),
        ("".into(), Some(50))
    );
    assert_eq!(db.blocks().unwrap(), [(identity(1), identity(3))]);
    assert_eq!(db.blocked_names(1), []);
    db.act(2, called("Mara")).unwrap();
    drop(db);
    let mut db = Store::open(&path).unwrap();
    assert_eq!(db.name_in(1, "group", 2).unwrap(), "Mara");
    drop(db);
    std::fs::remove_file(path).unwrap();
}

#[test]
fn a_failed_name_migration_leaves_v17_untouched_for_a_retry() {
    let path = std::env::temp_dir().join(format!("clarity-{}.sqlite", Uuid::new_v4()));
    write_v17(&path);
    // Collide late, after the new table, trigger and first column exist.
    let fixture = Connection::open(&path).unwrap();
    fixture
        .execute_batch("ALTER TABLE direct_archives ADD COLUMN name TEXT")
        .unwrap();
    let before = schema(&fixture);
    assert!(Store::open(&path).is_err());
    assert_eq!((version(&fixture), schema(&fixture)), (17, before));
    fixture
        .execute_batch("ALTER TABLE direct_archives DROP COLUMN name")
        .unwrap();
    drop(fixture);
    let mut db = Store::open(&path).unwrap();
    db.act(2, called("Mara")).unwrap();
    assert_eq!(db.name_in(1, "group", 2).unwrap(), "Mara");
    drop(db);
    std::fs::remove_file(path).unwrap();
}
