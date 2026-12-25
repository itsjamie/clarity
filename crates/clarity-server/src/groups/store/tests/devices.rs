use super::*;
use crate::groups::device_codes::DeviceCodes;
use std::time::Instant;

/// Device `n`, which acts for its own account or for `root`.
fn signer(n: u8, root: Option<u8>) -> Signer {
    Signer {
        key: [n; 32],
        acting_for: root.map(key),
    }
}

impl Store {
    /// What happens when device `n` sends a code that `root` made.
    fn let_in(&mut self, root: u8, n: u8, name: &str) -> Result<GroupReply, GroupError> {
        self.link_by_code(&signer(root, None), &[n; 32], name)
    }

    /// The devices of an account in the order of their numbers, with names.
    fn linked_devices(&mut self, n: u8) -> Vec<(u8, String)> {
        let listed = self.act(n, ListDevices).unwrap();
        named_devices(listed)
    }

    fn recovery_code(&mut self, n: u8, root: Option<u8>) -> GroupCommand {
        let issued = match root {
            Some(root) => self.delegated(n, root, IssueRecovery),
            None => self.act(n, IssueRecovery),
        };
        let Ok(GroupReply::RecoveryIssued { token }) = issued else {
            panic!()
        };
        Recover { token }
    }
}

fn named_devices(reply: GroupReply) -> Vec<(u8, String)> {
    let GroupReply::Devices {
        public_keys, names, ..
    } = reply
    else {
        panic!()
    };
    let names = names.expect("this server knows names");
    let named = |public_key: &String| names.iter().find(|n| n.public_key == *public_key);
    let mut devices: Vec<_> = public_keys
        .iter()
        .map(|key| {
            let name = named(key).map(|n| n.name.clone()).unwrap_or_default();
            (STANDARD.decode(key).unwrap()[0], name)
        })
        .collect();
    devices.sort();
    assert!(names.iter().all(|n| public_keys.contains(&n.public_key)));
    devices
}

fn linked_to(n: u8, name: Option<&str>) -> Result<GroupReply, GroupError> {
    Ok(GroupReply::DeviceLinked {
        public_key: key(n),
        name: name.map(str::to_owned),
    })
}

fn revoke(n: u8) -> GroupCommand {
    RevokeDevice { public_key: key(n) }
}

/// A group of three as schema 18 stored it. 1 has the devices 4 and 5, and 4
/// made an invitation. 2 has 4 as well. 3 was recovered by 6 and has 7.
/// Returns the group and the code of the invitation.
fn write_v18(path: &Path) -> (String, String) {
    let conn = Connection::open(path).unwrap();
    conn.execute_batch("PRAGMA foreign_keys=ON;").unwrap();
    for migration in &MIGRATIONS[..18] {
        conn.execute_batch(migration).unwrap();
    }
    let mut db = Store(conn, 1000);
    let group = db.create();
    db.add(2, &group);
    db.add(3, &group);
    let recover = db.recovery_code(3, None);
    db.act(6, recover).unwrap();
    for (root, n) in [(1, 4), (1, 5), (2, 4), (3, 7u8)] {
        db.0.execute(
            "INSERT INTO device_grants(account,device_key) VALUES(?1,?2)",
            params![identity(root), [n; 32]],
        )
        .unwrap();
    }
    let invite = CreateInvite {
        group_id: group.clone(),
        ttl_seconds: 60,
    };
    let GroupReply::InviteCreated { token, .. } = db.delegated(4, 1, invite).unwrap() else {
        panic!()
    };
    (group, token)
}

#[test]
fn a_table_that_only_an_unreleased_server_made_is_gone_and_backups_work() {
    let file = |end: &str| std::env::temp_dir().join(format!("clarity-{}.{end}", Uuid::new_v4()));
    let (path, copy) = (file("sqlite"), file("backup"));
    let conn = Connection::open(&path).unwrap();
    for migration in &MIGRATIONS[..19] {
        conn.execute_batch(migration).unwrap();
    }
    conn.execute_batch(
        "CREATE TABLE channel_activity(channel TEXT, author TEXT);
         CREATE INDEX activity_by_author ON channel_activity(author);",
    )
    .unwrap();
    drop(conn);
    drop(Store::open(&path).unwrap());
    crate::groups::snapshot::backup(&path, &copy).unwrap();
    std::fs::remove_file(path).unwrap();
    std::fs::remove_file(copy).unwrap();
}

#[test]
fn a_v18_database_keeps_every_linked_device_and_shows_none_of_them_with_a_name() {
    let path = std::env::temp_dir().join(format!("clarity-{}.sqlite", Uuid::new_v4()));
    let (group, invitation) = write_v18(&path);
    let unnamed = |devices: &[u8]| -> Vec<_> { devices.iter().map(|n| (*n, "".into())).collect() };
    // The second time is a restart without an upgrade.
    for _ in 0..2 {
        let mut db = Store::open(&path).unwrap();
        assert_eq!(super::profiles::version(&db.0), MIGRATIONS.len());
        assert_eq!(db.linked_devices(1), unnamed(&[4, 5]));
        assert_eq!(db.linked_devices(2), unnamed(&[4]));
        let recovered = db.delegated(6, 3, ListDevices).unwrap();
        assert_eq!(named_devices(recovered), unnamed(&[7]));
        for (n, root) in [(4, 1), (5, 1), (4, 2), (6, 3), (7, 3)] {
            let GroupReply::Snapshot { groups } = db.delegated(n, root, List).unwrap() else {
                panic!()
            };
            assert_eq!(groups[0].id, group, "{n} acts for {root}");
        }
    }
    // Removing a device still ends its invitations, and only that access.
    let mut db = Store::open(&path).unwrap();
    db.act(1, revoke(4)).unwrap();
    assert_eq!(db.delegated(4, 1, List), Err(GroupError::Forbidden));
    db.delegated(4, 2, List).unwrap();
    let redeem = Redeem { token: invitation };
    assert_eq!(db.act(8, redeem), Err(GroupError::InvalidInvite));
    db.let_in(1, 5, "Laptop").unwrap();
    drop(db);
    let mut db = Store::open(&path).unwrap();
    assert_eq!(db.linked_devices(1), [(5, "Laptop".into())]);
    drop(db);
    std::fs::remove_file(path).unwrap();
}

#[test]
fn a_failed_upgrade_leaves_v18_and_its_devices_untouched_for_a_retry() {
    let path = std::env::temp_dir().join(format!("clarity-{}.sqlite", Uuid::new_v4()));
    write_v18(&path);
    let fixture = Connection::open(&path).unwrap();
    fixture
        .execute_batch("ALTER TABLE device_grants ADD COLUMN name TEXT")
        .unwrap();
    let devices = |db: &Connection| {
        let query = "SELECT account,device_key FROM device_grants ORDER BY account,device_key";
        rows(db, query, [], |r| Ok((r.get(0)?, r.get(1)?))).unwrap()
    };
    let before: Vec<(String, [u8; 32])> = devices(&fixture);
    assert_eq!(before.len(), 4);
    assert!(Store::open(&path).is_err());
    assert_eq!(super::profiles::version(&fixture), 18);
    assert_eq!(devices(&fixture), before);
    fixture.execute_batch(UNDO_DEVICE_NAMES).unwrap();
    drop(fixture);
    let db = Store::open(&path).unwrap();
    assert_eq!(devices(&db.0), before);
    drop(db);
    std::fs::remove_file(path).unwrap();
}

#[test]
fn a_device_gets_in_whatever_it_calls_itself() {
    let mut db = Store::memory();
    db.create();
    let longest = "é".repeat(40);
    for (sent, stored) in [
        // No name at all, then one that looks blank, leaves the last one.
        ("", ""),
        ("  Pixel   9, Chrome ", "Pixel 9, Chrome"),
        ("", "Pixel 9, Chrome"),
        (" \u{a0} ", "Pixel 9, Chrome"),
        // Only what a shared name may have is kept.
        (&format!("{longest}e"), &longest),
        ("\u{202e}Mara's\0 Pho\u{200b}ne\n", "Mara's Phone"),
        (&identity(1), "Mara's Phone"),
    ] {
        assert_eq!(db.let_in(1, 2, sent), linked_to(1, None), "{sent:?}");
        assert_eq!(db.linked_devices(1), [(2, stored.into())], "{sent:?}");
    }
    let by_code = db.let_in(1, 3, &identity(1));
    assert_eq!(by_code, linked_to(1, None));
    let named = [(2, "Mara's Phone".into()), (3, "".into())];
    assert_eq!(db.linked_devices(1), named);
}

#[test]
fn the_name_of_a_device_ends_with_its_access() {
    let mut db = Store::memory();
    let group = db.create();
    db.add(2, &group);
    let relinked = |db: &mut Store| {
        assert_eq!(db.linked_devices(2), []);
        db.act(2, link(3)).unwrap();
        assert_eq!(db.linked_devices(2), [(3, "".into())]);
    };
    db.let_in(2, 3, "Phone").unwrap();
    db.act(2, revoke(3)).unwrap();
    relinked(&mut db);
    db.let_in(2, 3, "Phone").unwrap();
    let leave = Leave {
        group_id: group.clone(),
    };
    db.act(2, leave).unwrap();
    db.add(2, &group);
    relinked(&mut db);
    db.let_in(2, 3, "Phone").unwrap();
    let recover = db.recovery_code(2, None);
    db.act(4, recover).unwrap();
    let left = db.delegated(4, 2, ListDevices).unwrap();
    assert_eq!(named_devices(left), []);
    assert!(!exists(&db.0, "SELECT 1 FROM device_grants", []).unwrap());
}

#[test]
fn a_device_joins_by_code_under_the_rules_of_link_device() {
    let mut db = Store::memory();
    // Without a group there is nothing to share, and no way to remove it.
    assert_eq!(db.let_in(1, 2, ""), Err(GroupError::Forbidden));
    let group = db.create();
    assert_eq!(db.let_in(1, 1, ""), Err(GroupError::Invalid));
    for n in 2..=9 {
        assert_eq!(db.let_in(1, n, ""), linked_to(1, None));
    }
    assert_eq!(db.let_in(1, 10, ""), Err(GroupError::LimitReached));
    // One of the eight needs no room.
    let name = SetProfile {
        name: "Mara".into(),
    };
    db.act(1, name).unwrap();
    assert_eq!(db.let_in(1, 9, "Tablet"), linked_to(1, Some("Mara")));
    assert_eq!(db.linked_devices(1).len(), 8);
    assert_eq!(db.delegated(10, 1, List), Err(GroupError::Forbidden));
    // A linked device cannot let another one in.
    let by_device = db.link_by_code(&signer(2, Some(1)), &[9; 32], "");
    assert_eq!(by_device, Err(GroupError::Forbidden));

    db.add(11, &group);
    let recover = db.recovery_code(11, None);
    db.act(12, recover).unwrap();
    assert_eq!(db.let_in(11, 13, ""), Err(GroupError::Forbidden));
    let mut replaced = |n: u8| db.link_by_code(&signer(12, Some(11)), &[n; 32], "");
    // The answer names the account, not the device that stands in for it.
    assert_eq!(replaced(13), linked_to(11, None));
}

/// The database and the codes, used in the way the worker uses them.
struct Worker {
    db: Store,
    codes: DeviceCodes,
}

impl Worker {
    /// With the accounts 1 and 2 in one group.
    fn new() -> (Self, String) {
        let mut db = Store::memory();
        let group = db.create();
        db.add(2, &group);
        let codes = DeviceCodes::default();
        (Self { db, codes }, group)
    }

    fn link(&mut self, who: Signer, command: GroupCommand) -> Result<GroupReply, GroupError> {
        self.codes
            .execute(&mut self.db, who, command, Instant::now())
    }

    fn issue(&mut self, n: u8, root: Option<u8>) -> Result<String, GroupError> {
        match self.link(signer(n, root), IssueDeviceLink)? {
            GroupReply::DeviceLinkIssued { code, .. } => Ok(code),
            _ => panic!(),
        }
    }

    fn redeem(&mut self, n: u8, code: &str) -> Result<GroupReply, GroupError> {
        let (code, name) = (code.into(), None);
        self.link(signer(n, None), RedeemDeviceLink { code, name })
    }

    /// Any other command, which may change who has access.
    fn act(&mut self, n: u8, command: GroupCommand) {
        self.db.act(n, command).unwrap();
        self.codes.revalidate(&self.db);
    }
}

const GONE: Result<GroupReply, GroupError> = Err(GroupError::InvalidInvite);

#[test]
fn only_whoever_may_link_a_device_gets_a_code_for_one() {
    let (mut worker, _) = Worker::new();
    worker.db.act(1, link(3)).unwrap();
    let recover = worker.db.recovery_code(2, None);
    worker.act(4, recover);
    for (n, root) in [
        // Nobody without a group, no linked device, nobody for somebody else
        // and not the lost device of a recovered account.
        (5, None),
        (3, None),
        (3, Some(1)),
        (1, Some(2)),
        (2, None),
    ] {
        let refused = worker.issue(n, root);
        assert_eq!(refused, Err(GroupError::Forbidden), "{n} for {root:?}");
    }
    let own = worker.issue(1, None).unwrap();
    let recovered = worker.issue(4, Some(2)).unwrap();
    assert_eq!(worker.redeem(6, &recovered), linked_to(2, None));
    assert_eq!(worker.redeem(6, &own), linked_to(1, None));
    for root in [1, 2] {
        worker.db.delegated(6, root, List).unwrap();
    }
}

#[test]
fn a_device_that_a_recovery_replaced_is_not_told_that_the_code_is_its_own() {
    let (mut worker, _) = Worker::new();
    let recover = worker.db.recovery_code(1, None);
    worker.act(3, recover);
    let code = worker.issue(3, Some(1)).unwrap();
    assert_eq!(worker.redeem(3, &code), Err(GroupError::Invalid));
    assert_eq!(worker.redeem(1, &code), Err(GroupError::Forbidden));
    // Without a code that works it learns no more than anybody else.
    assert_eq!(worker.redeem(1, "23456789AB"), GONE);
    // Apps from before the codes know one answer for both.
    for n in [1, 3] {
        let refused = worker.db.delegated(3, 1, link(n));
        assert_eq!(refused, Err(GroupError::Invalid));
    }
    // With a new identity it is a device like any other.
    assert_eq!(worker.redeem(4, &code), linked_to(1, None));
}

#[test]
fn a_refusal_leaves_the_code_for_another_try() {
    let (mut worker, _) = Worker::new();
    for n in 11..=18 {
        worker.db.act(1, link(n)).unwrap();
    }
    let code = worker.issue(1, None).unwrap();
    assert_eq!(worker.redeem(1, &code), Err(GroupError::Invalid));
    assert_eq!(worker.redeem(3, &code), Err(GroupError::LimitReached));
    worker.act(1, revoke(11));
    // A device has to ask for itself.
    let redeem = RedeemDeviceLink {
        code: code.clone(),
        name: None,
    };
    let for_another = worker.link(signer(12, Some(1)), redeem);
    assert_eq!(for_another, Err(GroupError::Forbidden));
    let writable = |on: bool| format!("PRAGMA query_only={}", !on);
    worker.db.0.execute_batch(&writable(false)).unwrap();
    assert_eq!(worker.redeem(3, &code), Err(GroupError::Unavailable));
    worker.db.0.execute_batch(&writable(true)).unwrap();
    // Nobody got in so far, so it still works for any device.
    assert_eq!(worker.db.linked_devices(1).len(), 7);
    assert_eq!(worker.redeem(4, &code), linked_to(1, None));
    assert_eq!(worker.redeem(3, &code), GONE);
}

#[test]
fn a_code_ends_when_its_issuer_is_in_no_group_and_does_not_come_back() {
    let ways_out = |group: &str| {
        let (group_id, code) = (group.to_owned(), identity(2));
        let kick = Kick {
            group_id: group_id.clone(),
            code: code.clone(),
        };
        let ban = Ban {
            group_id: group_id.clone(),
            code,
        };
        let leave = Leave {
            group_id: group_id.clone(),
        };
        [(2, leave), (1, kick), (1, ban), (1, Delete { group_id })]
    };
    for way in 0..4 {
        for used in [false, true] {
            let (mut worker, first) = Worker::new();
            let second = worker.db.create();
            worker.db.add(2, &second);
            // 1 keeps a group without 2, and so its code.
            worker.db.create();
            let code = worker.issue(2, None).unwrap();
            let other = worker.issue(1, None).unwrap();
            let (n, end) = ways_out(&first)[way].clone();
            worker.act(n, end);
            if used {
                // One group is enough to keep it.
                assert_eq!(worker.redeem(3, &code), linked_to(2, None));
            }
            let (n, end) = ways_out(&second)[way].clone();
            worker.act(n, end);
            let third = worker.db.create();
            worker.db.add(2, &third);
            assert_eq!(worker.redeem(3, &code), GONE);
            assert_eq!(worker.db.linked_devices(2), []);
            assert_eq!(worker.redeem(3, &other), linked_to(1, None));
        }
    }
}

#[test]
fn a_recovery_ends_every_code_of_the_device_that_was_replaced() {
    for used in [false, true] {
        let (mut worker, _) = Worker::new();
        let other = worker.issue(2, None).unwrap();
        // First 5 takes over from 1, then 6 from 5.
        for (n, root, successor) in [(1, None, 5), (5, Some(1), 6)] {
            let code = worker.issue(n, root).unwrap();
            if used {
                assert_eq!(worker.redeem(3, &code), linked_to(1, None));
            }
            let recover = worker.db.recovery_code(n, root);
            worker.act(successor, recover);
            assert_eq!(worker.redeem(3, &code), GONE);
            assert_eq!(worker.db.delegated(3, 1, List), Err(GroupError::Forbidden));
        }
        assert_eq!(worker.redeem(3, &other), linked_to(2, None));
    }
}

#[test]
fn a_removed_device_does_not_come_back_with_its_code() {
    let (mut worker, _) = Worker::new();
    let code = worker.issue(1, None).unwrap();
    let other = worker.issue(2, None).unwrap();
    worker.redeem(3, &code).unwrap();
    worker.redeem(3, &other).unwrap();
    // Another device goes. That is no reason to end the code.
    worker.act(1, link(4));
    worker.act(1, revoke(4));
    assert_eq!(worker.redeem(3, &code), linked_to(1, None));
    worker.act(1, revoke(3));
    assert_eq!(worker.redeem(3, &code), GONE);
    // Not even when its owner lets it in again.
    worker.act(1, link(3));
    assert_eq!(worker.redeem(3, &code), GONE);
    assert_eq!(worker.redeem(3, &other), linked_to(2, None));
}

#[test]
fn a_code_ends_if_nobody_can_say_whether_its_issuer_has_the_right() {
    let (mut worker, _) = Worker::new();
    let code = worker.issue(1, None).unwrap();
    let rename = |from: &str, to: &str| format!("ALTER TABLE {from} RENAME TO {to}");
    let away = rename("primary_replacements", "unreadable");
    worker.db.0.execute_batch(&away).unwrap();
    worker.codes.revalidate(&worker.db);
    let back = rename("unreadable", "primary_replacements");
    worker.db.0.execute_batch(&back).unwrap();
    assert_eq!(worker.redeem(3, &code), GONE);
}
