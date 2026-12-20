//! Private groups. The worker owns one connection. Each command rechecks
//! authorization and builds its caller's snapshot in the same transaction.
use std::{path::Path, time::Duration};

use clarity_protocol::{
    ChannelKind, GroupChannel, GroupCommand, GroupError, GroupInvite, GroupMember, GroupReply,
    GroupRole, GroupSnapshot, MAX_GROUP_INVITE_TTL_SECONDS, MAX_GROUP_NAME_CHARS,
    MIN_GROUP_INVITE_TTL_SECONDS, code,
};
use rusqlite::{Connection, OptionalExtension, Params, TransactionBehavior, params};
use sha2::{Digest, Sha256};
use uuid::Uuid;

const MAX_GROUPS: usize = 128;
const MAX_MEMBERSHIPS: usize = 16;
const MAX_MEMBERS: usize = 32;
const MAX_CHANNELS: usize = 32;
const MAX_INVITES: usize = 32;
const MAX_BANS: usize = 128;

pub(super) struct Store(Connection);

impl Store {
    pub(super) fn open(path: &Path) -> anyhow::Result<Self> {
        #[cfg(unix)]
        if path != Path::new(":memory:") {
            use std::os::unix::fs::OpenOptionsExt;
            std::fs::OpenOptions::new()
                .write(true)
                .create(true)
                .truncate(false)
                .mode(0o600)
                .open(path)?;
        }
        let mut db = Connection::open(path)?;
        db.busy_timeout(Duration::from_secs(2))?;
        db.execute_batch("PRAGMA foreign_keys=ON; PRAGMA trusted_schema=OFF;")?;
        let mode: String = db.query_row("PRAGMA journal_mode=WAL", [], |r| r.get(0))?;
        anyhow::ensure!(
            mode == "wal" || path == Path::new(":memory:"),
            "WAL unavailable"
        );
        db.execute_batch("PRAGMA synchronous=FULL;")?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        match tx.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))? {
            0 => tx.execute_batch(include_str!("schema.sql"))?,
            1 => (),
            _ => anyhow::bail!("unsupported groups database version"),
        }
        tx.commit()?;
        Ok(Self(db))
    }

    pub(super) fn execute(
        &mut self,
        actor: &str,
        public_key: &[u8],
        command: GroupCommand,
        now: i64,
    ) -> Result<GroupReply, GroupError> {
        if public_key.len() != 32 || code::encode(public_key) != actor {
            return Err(GroupError::Forbidden);
        }
        self.run(actor, public_key, command, now).map_err(|e| e.0)
    }

    fn run(
        &mut self,
        actor: &str,
        key: &[u8],
        command: GroupCommand,
        now: i64,
    ) -> DbResult<GroupReply> {
        let tx = self
            .0
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        if exists(
            &tx,
            "SELECT 1 FROM identities WHERE code=?1 AND public_key<>?2",
            params![actor, key],
        )? {
            return Err(GroupError::Forbidden.into());
        }
        if matches!(
            command,
            GroupCommand::Create { .. } | GroupCommand::Redeem { .. }
        ) {
            tx.execute(
                "INSERT INTO identities(code,public_key) VALUES(?1,?2)
                 ON CONFLICT(code) DO NOTHING",
                params![actor, key],
            )?;
        }
        let token = apply(&tx, actor, command, now)?;
        let groups = snapshot(&tx, actor, now)?;
        tx.commit()?;
        Ok(match token {
            Some((invite_id, token)) => GroupReply::InviteCreated {
                groups,
                invite_id,
                token,
            },
            None => GroupReply::Snapshot { groups },
        })
    }
}

// Don't expose SQL, paths, codes or credentials through errors or logs.
struct Failure(GroupError);
type DbResult<T> = Result<T, Failure>;

impl From<GroupError> for Failure {
    fn from(value: GroupError) -> Self {
        Self(value)
    }
}
impl From<rusqlite::Error> for Failure {
    fn from(error: rusqlite::Error) -> Self {
        match error.sqlite_error().map(|e| e.extended_code) {
            Some(rusqlite::ffi::SQLITE_CONSTRAINT_UNIQUE) => Self(GroupError::Conflict),
            _ => Self(GroupError::Unavailable),
        }
    }
}

fn name(input: &str) -> DbResult<&str> {
    let clean = input.trim();
    if clean.is_empty()
        || clean.chars().count() > MAX_GROUP_NAME_CHARS
        || input.chars().any(char::is_control)
    {
        return Err(GroupError::Invalid.into());
    }
    Ok(clean)
}

fn exists(db: &Connection, query: &str, args: impl Params) -> DbResult<bool> {
    Ok(db.prepare_cached(query)?.exists(args)?)
}

fn capacity(db: &Connection, query: &str, args: impl Params, limit: usize) -> DbResult<()> {
    if db.query_row(query, args, |r| r.get::<_, usize>(0))? >= limit {
        return Err(GroupError::LimitReached.into());
    }
    Ok(())
}

fn require_found(count: usize) -> DbResult<()> {
    if count == 0 {
        return Err(GroupError::NotFound.into());
    }
    Ok(())
}

fn member(row: &rusqlite::Row<'_>) -> rusqlite::Result<GroupMember> {
    let role = if row.get::<_, bool>(1)? {
        GroupRole::Owner
    } else if row.get::<_, bool>(2)? {
        GroupRole::Moderator
    } else {
        GroupRole::Member
    };
    Ok(GroupMember {
        code: row.get(0)?,
        role,
    })
}

fn role(db: &Connection, group: &str, actor: &str) -> DbResult<GroupRole> {
    db.query_row(
        "SELECT code,code=owner,moderator FROM members JOIN groups ON id=group_id
         WHERE group_id=?1 AND code=?2",
        [group, actor],
        member,
    )
    .optional()?
    .map(|m| m.role)
    .ok_or(GroupError::Forbidden.into())
}

fn owner(db: &Connection, group: &str, actor: &str) -> DbResult<()> {
    if role(db, group, actor)? != GroupRole::Owner {
        return Err(GroupError::Forbidden.into());
    }
    Ok(())
}

fn manager(db: &Connection, group: &str, actor: &str) -> DbResult<GroupRole> {
    match role(db, group, actor)? {
        GroupRole::Member => Err(GroupError::Forbidden.into()),
        r => Ok(r),
    }
}

fn join(db: &Connection, group: &str, actor: &str) -> DbResult<()> {
    capacity(
        db,
        "SELECT count(*) FROM members WHERE code=?1",
        [actor],
        MAX_MEMBERSHIPS,
    )?;
    capacity(
        db,
        "SELECT count(*) FROM members WHERE group_id=?1",
        [group],
        MAX_MEMBERS,
    )?;
    db.execute(
        "INSERT INTO members(group_id,code) VALUES(?1,?2)",
        [group, actor],
    )?;
    Ok(())
}

fn add_channel(db: &Connection, group: &str, title: &str, kind: ChannelKind) -> DbResult<()> {
    capacity(
        db,
        "SELECT count(*) FROM channels WHERE group_id=?1",
        [group],
        MAX_CHANNELS,
    )?;
    let kind = match kind {
        ChannelKind::Text => "text",
        ChannelKind::Voice => "voice",
    };
    db.execute(
        "INSERT INTO channels(id,group_id,name,kind) VALUES(?1,?2,?3,?4)",
        params![Uuid::new_v4().to_string(), group, name(title)?, kind],
    )?;
    Ok(())
}

fn revoke_issued(db: &Connection, group: &str, actor: &str) -> DbResult<()> {
    db.execute(
        "DELETE FROM invites WHERE group_id=?1 AND issuer=?2",
        [group, actor],
    )?;
    Ok(())
}

fn apply(
    db: &Connection,
    actor: &str,
    command: GroupCommand,
    now: i64,
) -> DbResult<Option<(String, String)>> {
    use GroupCommand::*;
    match command {
        List => (),
        Create { name: title } => {
            capacity(db, "SELECT count(*) FROM groups", [], MAX_GROUPS)?;
            let id = Uuid::new_v4().to_string();
            db.execute(
                "INSERT INTO groups(id,name,owner) VALUES(?1,?2,?3)",
                params![id, name(&title)?, actor],
            )?;
            join(db, &id, actor)?;
            add_channel(db, &id, "general", ChannelKind::Text)?;
            add_channel(db, &id, "Lounge", ChannelKind::Voice)?;
        }
        Rename {
            group_id,
            name: title,
        } => {
            owner(db, &group_id, actor)?;
            db.execute(
                "UPDATE groups SET name=?1 WHERE id=?2",
                [name(&title)?, &group_id],
            )?;
        }
        Delete { group_id } => {
            owner(db, &group_id, actor)?;
            db.execute("DELETE FROM groups WHERE id=?1", [group_id])?;
        }
        CreateChannel {
            group_id,
            name: title,
            kind,
        } => {
            manager(db, &group_id, actor)?;
            add_channel(db, &group_id, &title, kind)?;
        }
        RenameChannel {
            group_id,
            channel_id,
            name: title,
        } => {
            manager(db, &group_id, actor)?;
            require_found(db.execute(
                "UPDATE channels SET name=?1 WHERE group_id=?2 AND id=?3",
                [name(&title)?, &group_id, &channel_id],
            )?)?;
        }
        DeleteChannel {
            group_id,
            channel_id,
        } => {
            manager(db, &group_id, actor)?;
            require_found(db.execute(
                "DELETE FROM channels WHERE group_id=?1 AND id=?2",
                [group_id, channel_id],
            )?)?;
        }
        SetRole {
            group_id,
            code,
            role: target,
        } => {
            owner(db, &group_id, actor)?;
            if target == GroupRole::Owner || code == actor {
                return Err(GroupError::Forbidden.into());
            }
            require_found(db.execute(
                "UPDATE members SET moderator=?1 WHERE group_id=?2 AND code=?3",
                params![target == GroupRole::Moderator, group_id, code],
            )?)?;
            if target == GroupRole::Member {
                revoke_issued(db, &group_id, &code)?;
            }
        }
        Transfer { group_id, code } => {
            owner(db, &group_id, actor)?;
            if code == actor {
                return Err(GroupError::Conflict.into());
            }
            require_found(db.execute(
                "UPDATE members SET moderator=0 WHERE group_id=?1 AND code=?2",
                [&group_id, &code],
            )?)?;
            db.execute("UPDATE groups SET owner=?1 WHERE id=?2", [&code, &group_id])?;
            revoke_issued(db, &group_id, actor)?;
        }
        Kick { group_id, code } => remove(db, &group_id, actor, &code, false)?,
        Ban { group_id, code } => remove(db, &group_id, actor, &code, true)?,
        Unban { group_id, code } => {
            manager(db, &group_id, actor)?;
            require_found(db.execute(
                "DELETE FROM bans WHERE group_id=?1 AND code=?2",
                [group_id, code],
            )?)?;
        }
        Leave { group_id } => {
            if role(db, &group_id, actor)? == GroupRole::Owner {
                return Err(GroupError::Forbidden.into());
            }
            db.execute(
                "DELETE FROM members WHERE group_id=?1 AND code=?2",
                [group_id.as_str(), actor],
            )?;
        }
        CreateInvite {
            group_id,
            ttl_seconds,
        } => {
            manager(db, &group_id, actor)?;
            if !(MIN_GROUP_INVITE_TTL_SECONDS..=MAX_GROUP_INVITE_TTL_SECONDS).contains(&ttl_seconds)
            {
                return Err(GroupError::Invalid.into());
            }
            let expiry = now
                .checked_add(i64::from(ttl_seconds))
                .ok_or(GroupError::Invalid)?;
            db.execute(
                "DELETE FROM invites WHERE group_id=?1 AND expires_at<=?2",
                params![group_id, now],
            )?;
            capacity(
                db,
                "SELECT count(*) FROM invites WHERE group_id=?1",
                [&group_id],
                MAX_INVITES,
            )?;
            let token = Uuid::new_v4().simple().to_string();
            let invite_id = Uuid::new_v4().to_string();
            db.execute(
                "INSERT INTO invites(id,group_id,issuer,digest,expires_at) VALUES(?1,?2,?3,?4,?5)",
                params![
                    invite_id,
                    group_id,
                    actor,
                    Sha256::digest(token.as_bytes()).as_slice(),
                    expiry
                ],
            )?;
            return Ok(Some((invite_id, token)));
        }
        Redeem { token } => {
            let digest = Sha256::digest(token.as_bytes());
            let group: String = db
                .query_row(
                    "SELECT group_id FROM invites WHERE digest=?1 AND expires_at>?2",
                    params![digest.as_slice(), now],
                    |r| r.get(0),
                )
                .optional()?
                .ok_or(GroupError::InvalidInvite)?;
            if exists(
                db,
                "SELECT 1 FROM bans WHERE group_id=?1 AND code=?2",
                [group.as_str(), actor],
            )? {
                return Err(GroupError::Forbidden.into());
            }
            if exists(
                db,
                "SELECT 1 FROM members WHERE group_id=?1 AND code=?2",
                [group.as_str(), actor],
            )? {
                return Err(GroupError::Conflict.into());
            }
            join(db, &group, actor)?;
            db.execute("DELETE FROM invites WHERE digest=?1", [digest.as_slice()])?;
        }
        RevokeInvite {
            group_id,
            invite_id,
        } => {
            manager(db, &group_id, actor)?;
            require_found(db.execute(
                "DELETE FROM invites WHERE group_id=?1 AND id=?2",
                [group_id, invite_id],
            )?)?;
        }
    }
    Ok(None)
}

fn remove(db: &Connection, group: &str, actor: &str, target: &str, ban: bool) -> DbResult<()> {
    let by = manager(db, group, actor)?;
    match role(db, group, target)? {
        GroupRole::Member => (),
        GroupRole::Moderator if by == GroupRole::Owner => (),
        _ => return Err(GroupError::Forbidden.into()),
    }
    if ban {
        capacity(
            db,
            "SELECT count(*) FROM bans WHERE group_id=?1",
            [group],
            MAX_BANS,
        )?;
        db.execute(
            "INSERT INTO bans(group_id,code) VALUES(?1,?2)",
            [group, target],
        )?;
    }
    db.execute(
        "DELETE FROM members WHERE group_id=?1 AND code=?2",
        [group, target],
    )?;
    Ok(())
}

fn rows<T>(
    db: &Connection,
    query: &str,
    args: impl Params,
    map: impl FnMut(&rusqlite::Row<'_>) -> rusqlite::Result<T>,
) -> rusqlite::Result<Vec<T>> {
    db.prepare_cached(query)?.query_map(args, map)?.collect()
}

fn snapshot(db: &Connection, actor: &str, now: i64) -> DbResult<Vec<GroupSnapshot>> {
    let memberships = rows(
        db,
        "SELECT id,name,code=owner OR moderator FROM groups JOIN members ON id=group_id WHERE code=?1 ORDER BY groups.rowid",
        [actor],
        |r| Ok((r.get::<_, String>(0)?, r.get(1)?, r.get::<_, bool>(2)?)),
    )?;
    let mut groups = Vec::with_capacity(memberships.len());
    for (id, name, can_manage) in memberships {
        let channels = rows(
            db,
            "SELECT id,name,kind FROM channels WHERE group_id=?1 ORDER BY rowid",
            [&id],
            |r| {
                let kind = match r.get::<_, String>(2)?.as_str() {
                    "text" => ChannelKind::Text,
                    "voice" => ChannelKind::Voice,
                    _ => return Err(rusqlite::Error::InvalidQuery),
                };
                Ok(GroupChannel {
                    id: r.get(0)?,
                    name: r.get(1)?,
                    kind,
                })
            },
        )?;
        let members = rows(
            db,
            "SELECT code,code=owner,moderator FROM members JOIN groups ON id=group_id
             WHERE group_id=?1 ORDER BY members.rowid",
            [&id],
            member,
        )?;
        let mut group = GroupSnapshot {
            id,
            name,
            channels,
            members,
            bans: vec![],
            invites: vec![],
        };
        if can_manage {
            group.bans = rows(
                db,
                "SELECT code FROM bans WHERE group_id=?1 ORDER BY code",
                [&group.id],
                |r| r.get(0),
            )?;
            group.invites = rows(
                db,
                "SELECT id,expires_at FROM invites WHERE group_id=?1 AND expires_at>?2
                 ORDER BY expires_at,rowid",
                params![group.id, now],
                |r| {
                    Ok(GroupInvite {
                        id: r.get(0)?,
                        expires_at: r.get(1)?,
                    })
                },
            )?;
        }
        groups.push(group);
    }
    Ok(groups)
}

#[cfg(test)]
mod tests {
    use super::*;
    use GroupCommand::*;

    fn identity(n: u8) -> String {
        code::encode(&[n; 32])
    }

    impl Store {
        fn memory() -> Self {
            Self::open(Path::new(":memory:")).unwrap()
        }
        fn act(&mut self, n: u8, command: GroupCommand) -> Result<GroupReply, GroupError> {
            self.execute(&identity(n), &[n; 32], command, 100)
        }
        fn groups(&mut self, n: u8) -> Vec<GroupSnapshot> {
            let GroupReply::Snapshot { groups } = self.act(n, List).unwrap() else {
                panic!()
            };
            groups
        }
        fn create(&mut self) -> String {
            self.act(
                1,
                Create {
                    name: "  Friends  ".into(),
                },
            )
            .unwrap();
            self.groups(1).pop().unwrap().id
        }
        fn invite(&mut self, n: u8, id: &str) -> String {
            let GroupReply::InviteCreated { token, .. } = self
                .act(
                    n,
                    CreateInvite {
                        group_id: id.into(),
                        ttl_seconds: 60,
                    },
                )
                .unwrap()
            else {
                panic!()
            };
            token
        }
        fn add(&mut self, n: u8, id: &str) {
            let token = self.invite(1, id);
            self.act(n, Redeem { token }).unwrap();
        }
    }

    #[test]
    fn wal_restart_preserves_members_channels_and_bans_and_rejects_newer_schema() {
        let path = std::env::temp_dir().join(format!("clarity-{}.sqlite", Uuid::new_v4()));
        let mut db = Store::open(&path).unwrap();
        let id = db.create();
        db.add(2, &id);
        db.add(3, &id);
        db.act(
            1,
            Ban {
                group_id: id.clone(),
                code: identity(3),
            },
        )
        .unwrap();
        db.act(
            1,
            CreateChannel {
                group_id: id.clone(),
                name: "Games".into(),
                kind: ChannelKind::Voice,
            },
        )
        .unwrap();
        let token = db.invite(1, &id);
        let before = db.groups(1);
        assert_eq!(before[0].name, "Friends");
        assert_eq!(before[0].channels.len(), 3);
        assert_eq!(before[0].members.len(), 2);
        assert_eq!(before[0].bans, [identity(3)]);
        assert_eq!(before[0].invites.len(), 1);
        drop(db);
        let mut db = Store::open(&path).unwrap();
        assert_eq!(db.groups(1), before);
        let view = db.groups(2);
        assert!(view[0].bans.is_empty() && view[0].invites.is_empty());
        assert!(db.groups(3).is_empty());
        assert_eq!(
            db.act(
                3,
                Redeem {
                    token: token.clone()
                }
            ),
            Err(GroupError::Forbidden)
        );
        db.act(
            1,
            Unban {
                group_id: id.clone(),
                code: identity(3),
            },
        )
        .unwrap();
        db.act(3, Redeem { token }).unwrap();
        db.act(1, Delete { group_id: id }).unwrap();
        assert!(db.groups(2).is_empty());
        assert!(
            !db.0
                .prepare("SELECT 1 FROM identities")
                .unwrap()
                .exists([])
                .unwrap()
        );
        db.0.execute_batch("PRAGMA user_version=2").unwrap();
        drop(db);
        assert!(Store::open(&path).is_err());
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn invalid_expired_revoked_and_replayed_tokens_never_join() {
        let mut db = Store::memory();
        let id = db.create();
        for ttl_seconds in [59, 604801] {
            assert_eq!(
                db.act(
                    1,
                    CreateInvite {
                        group_id: id.clone(),
                        ttl_seconds
                    }
                ),
                Err(GroupError::Invalid)
            );
        }
        let token = db.invite(1, &id);
        let invite_id = db.groups(1)[0].invites[0].id.clone();
        db.act(
            1,
            RevokeInvite {
                group_id: id.clone(),
                invite_id,
            },
        )
        .unwrap();
        assert_eq!(db.act(2, Redeem { token }), Err(GroupError::InvalidInvite));
        let token = db.invite(1, &id);
        assert_eq!(
            db.execute(&identity(2), &[2; 32], Redeem { token }, 160),
            Err(GroupError::InvalidInvite)
        );
        let token = db.invite(1, &id);
        db.act(
            2,
            Redeem {
                token: token.clone(),
            },
        )
        .unwrap();
        assert_eq!(db.act(3, Redeem { token }), Err(GroupError::InvalidInvite));
        assert!(db.groups(3).is_empty());
    }

    #[test]
    fn privilege_changes_invalidate_issued_invites_and_owner_cannot_leave() {
        let mut db = Store::memory();
        let id = db.create();
        db.add(2, &id);
        db.add(3, &id);
        let set = |role| SetRole {
            group_id: id.clone(),
            code: identity(2),
            role,
        };
        let ban = |n| Ban {
            group_id: id.clone(),
            code: identity(n),
        };
        let leave = Leave {
            group_id: id.clone(),
        };
        assert_eq!(db.act(1, leave.clone()), Err(GroupError::Forbidden));
        assert_eq!(
            db.act(2, set(GroupRole::Moderator)),
            Err(GroupError::Forbidden)
        );
        assert_eq!(db.act(1, set(GroupRole::Owner)), Err(GroupError::Forbidden));
        assert_eq!(db.act(2, ban(3)), Err(GroupError::Forbidden));
        db.act(1, set(GroupRole::Moderator)).unwrap();
        assert_eq!(db.act(2, ban(1)), Err(GroupError::Forbidden));
        assert_eq!(db.act(2, ban(2)), Err(GroupError::Forbidden));
        db.act(
            2,
            Kick {
                group_id: id.clone(),
                code: identity(3),
            },
        )
        .unwrap();
        assert!(db.groups(3).is_empty());
        let token = db.invite(2, &id);
        db.act(1, set(GroupRole::Member)).unwrap();
        assert_eq!(db.act(3, Redeem { token }), Err(GroupError::InvalidInvite));
        let token = db.invite(1, &id);
        db.act(
            1,
            Transfer {
                group_id: id.clone(),
                code: identity(2),
            },
        )
        .unwrap();
        assert_eq!(db.act(3, Redeem { token }), Err(GroupError::InvalidInvite));
        assert_eq!(
            db.act(
                1,
                Delete {
                    group_id: id.clone()
                }
            ),
            Err(GroupError::Forbidden)
        );
        db.act(1, leave.clone()).unwrap();
        assert_eq!(db.act(2, leave), Err(GroupError::Forbidden));
        db.act(2, Delete { group_id: id }).unwrap();
    }

    #[test]
    fn channel_permissions_scope_names_and_ids_to_one_group() {
        let mut db = Store::memory();
        let first = db.create();
        let second = db.create();
        let channel_id = db.groups(1)[0].channels[0].id.clone();
        db.add(2, &first);
        let rename = |group_id: String| RenameChannel {
            group_id,
            channel_id: channel_id.clone(),
            name: "Town".into(),
        };
        assert_eq!(db.act(2, rename(first.clone())), Err(GroupError::Forbidden));
        assert_eq!(db.act(1, rename(second)), Err(GroupError::NotFound));
        db.act(
            1,
            SetRole {
                group_id: first.clone(),
                code: identity(2),
                role: GroupRole::Moderator,
            },
        )
        .unwrap();
        db.act(2, rename(first.clone())).unwrap();
        assert_eq!(db.groups(2)[0].channels[0].name, "Town");
        assert_eq!(
            db.act(
                2,
                CreateChannel {
                    group_id: first.clone(),
                    name: "town".into(),
                    kind: ChannelKind::Text
                }
            ),
            Err(GroupError::Conflict)
        );
        db.act(
            2,
            DeleteChannel {
                group_id: first.clone(),
                channel_id,
            },
        )
        .unwrap();
        db.act(
            1,
            Rename {
                group_id: first,
                name: "Friends 2".into(),
            },
        )
        .unwrap();
        assert_eq!(db.groups(2)[0].name, "Friends 2");
    }

    #[test]
    fn failed_creation_rolls_back_group_and_key_pin_and_enforces_membership_cap() {
        let mut db = Store::memory();
        for title in [
            "  ".into(),
            "a\nb".into(),
            "x".repeat(MAX_GROUP_NAME_CHARS + 1),
        ] {
            assert_eq!(db.act(1, Create { name: title }), Err(GroupError::Invalid));
        }
        assert!(
            !db.0
                .prepare("SELECT 1 FROM identities")
                .unwrap()
                .exists([])
                .unwrap()
        );
        for _ in 0..MAX_MEMBERSHIPS {
            db.create();
        }
        assert_eq!(
            db.act(
                1,
                Create {
                    name: "Full".into()
                }
            ),
            Err(GroupError::LimitReached)
        );
        assert_eq!(
            db.0.query_row("SELECT count(*) FROM groups", [], |r| r.get::<_, usize>(0))
                .unwrap(),
            MAX_MEMBERSHIPS
        );
    }

    #[test]
    fn concurrent_redeemers_cannot_both_claim_one_invitation() {
        let path = std::env::temp_dir().join(format!("clarity-{}.sqlite", Uuid::new_v4()));
        let mut first = Store::open(&path).unwrap();
        let mut second = Store::open(&path).unwrap();
        let group = first.create();
        let token = first.invite(1, &group);
        let barrier = std::sync::Barrier::new(2);
        let results = std::thread::scope(|scope| {
            let other = scope.spawn(|| {
                barrier.wait();
                second.act(
                    2,
                    Redeem {
                        token: token.clone(),
                    },
                )
            });
            barrier.wait();
            [
                first.act(
                    3,
                    Redeem {
                        token: token.clone(),
                    },
                ),
                other.join().unwrap(),
            ]
        });
        assert_eq!(results.iter().filter(|r| r.is_ok()).count(), 1);
        assert!(results.contains(&Err(GroupError::InvalidInvite)));
        assert_eq!(first.groups(1)[0].members.len(), 2);
        drop(first);
        drop(second);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn capacity_errors_preserve_valid_invites_and_expiry_frees_slots() {
        let mut db = Store::memory();
        let id = db.create();
        for n in 2..=MAX_MEMBERS as u8 {
            db.add(n, &id);
        }
        let token = db.invite(1, &id);
        let redeem = Redeem { token };
        assert_eq!(db.act(33, redeem.clone()), Err(GroupError::LimitReached));
        db.act(
            2,
            Leave {
                group_id: id.clone(),
            },
        )
        .unwrap();
        db.act(33, redeem).unwrap();
        for _ in 0..MAX_INVITES {
            db.invite(1, &id);
        }
        let invite = CreateInvite {
            group_id: id,
            ttl_seconds: 60,
        };
        assert_eq!(db.act(1, invite.clone()), Err(GroupError::LimitReached));
        db.execute(&identity(1), &[1; 32], invite, 160).unwrap();
        assert_eq!(db.groups(1)[0].invites.len(), 1);
    }

    #[test]
    fn matching_code_cannot_override_a_different_pinned_key() {
        let mut db = Store::memory();
        db.create();
        // Simulate a short-code collision by changing the pinned public key.
        db.0.execute("UPDATE identities SET public_key=?1", [&[2u8; 32][..]])
            .unwrap();
        assert_eq!(db.act(1, List), Err(GroupError::Forbidden));
    }
}
