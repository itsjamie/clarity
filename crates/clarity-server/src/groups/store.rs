//! Private groups. The worker owns one connection. Each command rechecks
//! authorization and builds its caller's snapshot in the same transaction.
use std::{path::Path, time::Duration};

mod direct;
pub(super) mod files;
pub(super) mod media;
mod messages;
mod profile;
use super::{Online, activity::Update, device_codes::Signer};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use clarity_protocol::{
    ChannelKind, DeviceName, GroupChannel, GroupCommand, GroupError, GroupInvite, GroupMember,
    GroupReply, GroupRole, GroupSnapshot, InvitationPreview, MAX_GROUP_INVITE_TTL_SECONDS,
    MAX_GROUP_NAME_CHARS, MIN_GROUP_INVITE_TTL_SECONDS, code,
};
use rusqlite::{Connection, OptionalExtension, Params, TransactionBehavior, params};
use sha2::{Digest, Sha256};
use uuid::Uuid;

// The index is the version before applying the script. Backup validation
// replays the same prefix in memory, never migrating the operator's file.
pub(super) const MIGRATIONS: &[&str] = &[
    include_str!("schema.sql"),
    include_str!("devices.sql"),
    include_str!("recovery.sql"),
    include_str!("blocks.sql"),
    include_str!("roster.sql"),
    include_str!("voice_roster.sql"),
    include_str!("messages.sql"),
    include_str!("read_positions.sql"),
    include_str!("message_changes.sql"),
    include_str!("direct.sql"),
    include_str!("mentions.sql"),
    include_str!("archives.sql"),
    include_str!("replies.sql"),
    include_str!("reactions.sql"),
    include_str!("attachments.sql"),
    include_str!("hidden_requests.sql"),
    include_str!("longer_messages.sql"),
    include_str!("profiles.sql"),
    include_str!("emoji_reactions.sql"),
    include_str!("device_names.sql"),
    include_str!("media.sql"),
];

const MAX_GROUPS: usize = 128;
const MAX_MEMBERSHIPS: usize = 16;
const MAX_MEMBERS: usize = 32;
const MAX_CHANNELS: usize = 32;
const MAX_INVITES: usize = 32;
const MAX_BANS: usize = 128;
const MAX_DEVICES: usize = 8;

pub(super) struct Store(Connection, usize);

pub(super) struct Commit {
    pub reply: GroupReply,
    pub update: Option<Update>,
    pub blocks: Option<Vec<(String, String)>>,
}

impl From<GroupReply> for Commit {
    fn from(reply: GroupReply) -> Self {
        Self {
            reply,
            update: None,
            blocks: None,
        }
    }
}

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
        let version: usize = tx.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        let pending = MIGRATIONS
            .get(version..)
            .ok_or_else(|| anyhow::anyhow!("unsupported groups database version"))?;
        for sql in pending {
            tx.execute_batch(sql)?;
        }
        tx.commit()?;
        Ok(Self(db, 1000))
    }

    pub(super) fn configure_history(&mut self, keep: usize) -> anyhow::Result<()> {
        anyhow::ensure!(
            (1..=10000).contains(&keep),
            "GROUPS_HISTORY_LIMIT must be between 1 and 10000"
        );
        let tx = self
            .0
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let channels = tx
            .prepare("SELECT id FROM channels WHERE kind='text'")?
            .query_map([], |r| r.get::<_, String>(0))?
            .collect::<Result<Vec<_>, _>>()?;
        for channel in channels {
            messages::prune(&tx, &channel, keep)?;
        }
        tx.commit()?;
        self.1 = keep;
        Ok(())
    }

    pub(super) fn blocks(&self) -> rusqlite::Result<Vec<(String, String)>> {
        read_blocks(&self.0)
    }

    #[cfg(test)]
    fn execute(
        &mut self,
        actor: &str,
        public_key: &[u8],
        command: GroupCommand,
        now: i64,
    ) -> Result<GroupReply, GroupError> {
        self.execute_as(actor, public_key, None, command, now, &Online::default())
            .map(|commit| commit.reply)
    }

    pub(super) fn execute_as(
        &mut self,
        actor: &str,
        public_key: &[u8],
        acting_for: Option<&str>,
        command: GroupCommand,
        now: i64,
        online: &Online,
    ) -> Result<Commit, GroupError> {
        if public_key.len() != 32 || code::encode(public_key) != actor {
            return Err(GroupError::Forbidden);
        }
        self.run(actor, public_key, acting_for, command, now, online)
            .map_err(|e| e.0)
    }

    fn run(
        &mut self,
        actor: &str,
        key: &[u8],
        acting_for: Option<&str>,
        command: GroupCommand,
        now: i64,
        online: &Online,
    ) -> DbResult<Commit> {
        let tx = self
            .0
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let signer = actor;
        let account = principal(&tx, actor, key, acting_for, &command)?;
        let actor = account.as_str();
        if matches!(
            command,
            GroupCommand::EditMessage { .. }
                | GroupCommand::DeleteMessage { .. }
                | GroupCommand::MarkRead { .. }
                | GroupCommand::History { .. }
                | GroupCommand::SearchMessages { .. }
                | GroupCommand::React { .. }
                | GroupCommand::SetReaction { .. }
                | GroupCommand::PostMessage { .. }
        ) {
            let carried = messages::Carried::Nothing;
            let (reply, update) =
                messages::execute(&tx, actor, signer, command, now, self.1, carried)?;
            tx.commit()?;
            return Ok(Commit {
                update,
                ..reply.into()
            });
        }
        if matches!(
            command,
            GroupCommand::Block { .. } | GroupCommand::Unblock { .. } | GroupCommand::ListBlocks
        ) {
            let before = tx.total_changes();
            let reply = personal_blocks(&tx, actor, signer, key, command, now)?;
            // Reading the new policy is part of the write. A read failure
            // must roll back the block, so a retry cannot skip publication.
            let mut commit = Commit::from(reply);
            if before != tx.total_changes() {
                commit.blocks = Some(read_blocks(&tx)?);
                // Only the account that blocks somebody may hear of it.
                commit.update = Some(Update {
                    channels: rows(
                        &tx,
                        "SELECT c.id FROM channels c JOIN members m ON m.group_id=c.group_id
                         WHERE m.code=?1 AND c.kind='text'",
                        [actor],
                        |row| row.get(0),
                    )?,
                    by: actor.to_owned(),
                    hidden_from: vec![],
                });
            }
            tx.commit()?;
            return Ok(commit);
        }
        if let GroupCommand::Recover { token } = command {
            let reply = recover(&tx, key, &token)?;
            tx.commit()?;
            return Ok(reply.into());
        }
        if matches!(
            command,
            GroupCommand::IssueRecovery
                | GroupCommand::ListDevices
                | GroupCommand::LinkDevice { .. }
                | GroupCommand::RevokeDevice { .. }
        ) {
            let reply = devices(&tx, actor, key, command)?;
            tx.commit()?;
            return Ok(reply.into());
        }
        if acting_for.is_none()
            && matches!(
                command,
                GroupCommand::Create { .. } | GroupCommand::Redeem { .. }
            )
        {
            tx.execute(
                "INSERT INTO identities(code,public_key) VALUES(?1,?2)
                 ON CONFLICT(code) DO NOTHING",
                params![actor, key],
            )?;
        }
        let left = match &command {
            GroupCommand::Leave { group_id }
            | GroupCommand::Kick { group_id, .. }
            | GroupCommand::Ban { group_id, .. } => Some(group_id.clone()),
            _ => None,
        };
        let token = apply(&tx, actor, acting_for.map(|_| key), key, command, now)?;
        // Reactions go with the person. Everybody sees in the roster who left.
        let update = match left {
            Some(group) => Some(Update {
                channels: rows(
                    &tx,
                    "SELECT id FROM channels WHERE group_id=?1 AND kind='text'",
                    [group],
                    |row| row.get(0),
                )?,
                by: actor.to_owned(),
                hidden_from: vec![Default::default()],
            }),
            None => None,
        };
        let groups = snapshot(&tx, actor, signer, key, now, online)?;
        tx.commit()?;
        let reply = match token {
            Some((invite_id, token)) => GroupReply::InviteCreated {
                groups,
                invite_id,
                token,
            },
            None => GroupReply::Snapshot { groups },
        };
        Ok(Commit {
            update,
            ..reply.into()
        })
    }
}

fn principal(
    tx: &Connection,
    actor: &str,
    key: &[u8],
    acting_for: Option<&str>,
    command: &GroupCommand,
) -> DbResult<String> {
    if exists(
        tx,
        "SELECT 1 FROM identities WHERE code=?1 AND public_key<>?2",
        params![actor, key],
    )? {
        return Err(GroupError::Forbidden.into());
    }
    let signer = actor;
    let account;
    let actor = if let Some(root) = acting_for {
        let root = decode_key(root)?;
        account = code::encode(&root);
        let replacement = exists(
            tx,
            "SELECT 1 FROM primary_replacements JOIN identities ON account=code
                 WHERE public_key=?1 AND signer=?2",
            params![root, key],
        )?;
        if !replacement
            && !exists(
                tx,
                "SELECT 1 FROM device_grants JOIN identities ON account=code
                 WHERE public_key=?1 AND device_key=?2",
                params![root, key],
            )?
        {
            return Err(GroupError::Forbidden.into());
        }
        authorize_device(tx, signer, replacement, command)?;
        account.as_str()
    } else {
        if exists(
            tx,
            "SELECT 1 FROM primary_replacements WHERE account=?1",
            [actor],
        )? {
            return Err(GroupError::Forbidden.into());
        }
        actor
    };

    Ok(actor.to_owned())
}

impl Store {
    pub(super) fn voice_member(
        &self,
        key: &[u8; 32],
        acting_for: Option<&str>,
        command: &GroupCommand,
    ) -> Result<String, GroupError> {
        let GroupCommand::JoinVoice {
            group_id,
            channel_id,
        } = command
        else {
            return Err(GroupError::Invalid);
        };
        let actor =
            principal(&self.0, &code::encode(key), key, acting_for, command).map_err(|e| e.0)?;
        role(&self.0, group_id, &actor).map_err(|e| e.0)?;
        if !exists(
            &self.0,
            "SELECT 1 FROM channels WHERE group_id=?1 AND id=?2 AND kind='voice'",
            params![group_id, channel_id],
        )
        .map_err(|e| e.0)?
        {
            return Err(GroupError::NotFound);
        }
        Ok(actor)
    }
}

impl Store {
    /// What an invitation shows to whoever has it, as long as it works.
    pub(super) fn preview(&self, code: &str, now: i64) -> Result<InvitationPreview, GroupError> {
        let preview = self.0.query_row(
            "SELECT groups.id,groups.name,profiles.name,
                    (SELECT count(*) FROM members WHERE group_id=groups.id)
             FROM invites JOIN groups ON groups.id=group_id LEFT JOIN profiles ON account=issuer
             WHERE digest=?1 AND expires_at>?2",
            params![typed_digest(code).as_ref(), now],
            |r| {
                let members = r.get(3)?;
                Ok(InvitationPreview {
                    id: r.get(0)?,
                    group: r.get(1)?,
                    from: r.get(2)?,
                    members,
                    full: members as usize >= MAX_MEMBERS,
                })
            },
        );
        preview.map_err(|error| match error {
            rusqlite::Error::QueryReturnedNoRows => GroupError::InvalidInvite,
            _ => GroupError::Unavailable,
        })
    }
}

// Check the signing identity as well as the account. Enumerate commands
// explicitly so future operations must choose a delegation policy.
fn authorize_device(
    db: &Connection,
    signer: &str,
    replacement: bool,
    command: &GroupCommand,
) -> DbResult<()> {
    use GroupCommand::*;
    let group = match command {
        ListDevices | LinkDevice { .. } | IssueDeviceLink | RevokeDevice { .. } | IssueRecovery
            if replacement =>
        {
            return Ok(());
        }
        Create { .. }
        | Recover { .. }
        | RedeemDeviceLink { .. }
        | IssueRecovery
        | ListDevices
        | IssueDeviceLink
        | LinkDevice { .. }
        | RevokeDevice { .. } => {
            return Err(GroupError::Forbidden.into());
        }
        // List filters each row. Redemption checks the group after token lookup.
        AcceptDirect { .. }
        | EndDirect { .. }
        | EraseArchive { .. }
        | DismissDirect { .. }
        | RefreshVoice
        | LeaveVoice
        | List
        | Redeem { .. }
        | SetProfile { .. }
        | Block { .. }
        | Unblock { .. }
        | ListBlocks => {
            return Ok(());
        }
        SetNotifications { group_id, .. }
        | RequestDirect { group_id, .. }
        | EditMessage { group_id, .. }
        | DeleteMessage { group_id, .. }
        | MarkRead { group_id, .. }
        | History { group_id, .. }
        | SearchMessages { group_id, .. }
        | React { group_id, .. }
        | SetReaction { group_id, .. }
        | PostMessage { group_id, .. }
        | JoinVoice { group_id, .. }
        | SetPresence { group_id, .. }
        | Rename { group_id, .. }
        | Delete { group_id }
        | CreateChannel { group_id, .. }
        | RenameChannel { group_id, .. }
        | DeleteChannel { group_id, .. }
        | SetRole { group_id, .. }
        | Transfer { group_id, .. }
        | Kick { group_id, .. }
        | Ban { group_id, .. }
        | Unban { group_id, .. }
        | Leave { group_id }
        | CreateInvite { group_id, .. }
        | RevokeInvite { group_id, .. } => group_id,
    };
    if exists(
        db,
        "SELECT 1 FROM bans WHERE group_id=?1 AND code=?2",
        params![group, signer],
    )? {
        return Err(GroupError::Forbidden.into());
    }
    Ok(())
}

fn read_blocks(db: &Connection) -> rusqlite::Result<Vec<(String, String)>> {
    rows(db, "SELECT account,target FROM blocks", [], |row| {
        Ok((row.get(0)?, row.get(1)?))
    })
}

fn personal_blocks(
    db: &Connection,
    actor: &str,
    signer: &str,
    key: &[u8],
    command: GroupCommand,
    now: i64,
) -> DbResult<GroupReply> {
    let normalize = |code: &str| {
        code::normalize(code)
            .filter(|target| target != actor)
            .ok_or(GroupError::Invalid)
    };
    match command {
        GroupCommand::ListBlocks => (),
        GroupCommand::Block { code } => {
            let target = normalize(&code)?;
            if !exists(db, "SELECT 1 FROM members WHERE code=?1", [actor])? {
                return Err(GroupError::Forbidden.into());
            }
            if !exists(
                db,
                "SELECT 1 FROM blocks WHERE account=?1 AND target=?2",
                [actor, &target],
            )? {
                capacity(
                    db,
                    "SELECT count(*) FROM blocks WHERE account=?1",
                    [actor],
                    64,
                )?;
                capacity(db, "SELECT count(*) FROM blocks", [], 8192)?;
                let seen = snapshot(db, actor, signer, key, now, &Online::default())?;
                db.execute(
                    "INSERT INTO blocks(account,target,name) VALUES(?1,?2,?3)",
                    params![actor, target, profile::shown(&seen, &target)],
                )?;
            }
        }
        GroupCommand::Unblock { code } => {
            db.execute(
                "DELETE FROM blocks WHERE account=?1 AND target=?2",
                [actor, &normalize(&code)?],
            )?;
        }
        _ => return Err(GroupError::Invalid.into()),
    }
    Ok(GroupReply::Blocks {
        codes: rows(
            db,
            "SELECT target FROM blocks WHERE account=?1 ORDER BY target",
            [actor],
            |row| row.get(0),
        )?,
        names: Some(profile::kept(
            db,
            "SELECT target,name FROM blocks WHERE account=?1 AND name IS NOT NULL ORDER BY target",
            [actor],
        )?),
    })
}

fn decode_key(value: &str) -> DbResult<[u8; 32]> {
    STANDARD
        .decode(value)
        .map_err(|_| GroupError::Invalid)?
        .try_into()
        .map_err(|_| GroupError::Invalid.into())
}

/// The digest of an invitation or recovery code as somebody typed or pasted
/// it. The codes are lower-case hex, and a phone likes to start with a capital.
fn typed_digest(code: &str) -> impl AsRef<[u8]> + use<> {
    Sha256::digest(code.trim().to_ascii_lowercase().as_bytes())
}

/// Redemption, authority rotation and revocation share the caller's
/// immediate transaction. The signer still has its own separate account.
fn recover(db: &Connection, key: &[u8], token: &str) -> DbResult<GroupReply> {
    let digest = typed_digest(token);
    let (account, public_key) = db
        .query_row(
            "SELECT account, public_key FROM recovery_tokens JOIN identities ON account=code
         WHERE digest=?1 AND public_key<>?2
           AND NOT EXISTS (SELECT 1 FROM primary_replacements p
                           WHERE p.account=recovery_tokens.account AND p.signer=?2)",
            params![digest.as_ref(), key],
            |r| Ok((r.get::<_, String>(0)?, r.get::<_, [u8; 32]>(1)?)),
        )
        .optional()?
        .ok_or(GroupError::Forbidden)?;
    if exists(
        db,
        "SELECT 1 FROM members JOIN bans USING(group_id)
                    WHERE members.code=?1 AND bans.code=?2",
        params![account, code::encode(key)],
    )? {
        return Err(GroupError::Forbidden.into());
    }
    db.execute("DELETE FROM recovery_tokens WHERE account=?1", [&account])?;
    db.execute("DELETE FROM device_grants WHERE account=?1", [&account])?;
    db.execute("DELETE FROM invites WHERE issuer=?1", [&account])?;
    db.execute("DELETE FROM direct_requests WHERE sender=?1", [&account])?;
    db.execute(
        "INSERT INTO primary_replacements(account,signer) VALUES(?1,?2)
        ON CONFLICT(account) DO UPDATE SET signer=excluded.signer",
        params![account, key],
    )?;
    Ok(GroupReply::Recovered {
        public_key: STANDARD.encode(public_key),
    })
}

fn devices(
    db: &Connection,
    actor: &str,
    key: &[u8],
    command: GroupCommand,
) -> DbResult<GroupReply> {
    in_any_group(db, actor)?;
    match command {
        GroupCommand::IssueRecovery => {
            let token = format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple());
            let digest = Sha256::digest(token.as_bytes());
            db.execute(
                "INSERT INTO recovery_tokens(account,digest) VALUES(?1,?2)
                ON CONFLICT(account) DO UPDATE SET digest=excluded.digest",
                params![actor, digest.as_slice()],
            )?;
            return Ok(GroupReply::RecoveryIssued { token });
        }
        GroupCommand::ListDevices => (),
        GroupCommand::LinkDevice { public_key } => {
            if !grant(db, actor, key, &decode_key(&public_key)?)? {
                return Err(GroupError::Conflict.into());
            }
        }
        GroupCommand::RevokeDevice { public_key } => {
            let device = decode_key(&public_key)?;
            require_found(db.execute(
                "DELETE FROM device_grants WHERE account=?1 AND device_key=?2",
                params![actor, device],
            )?)?;
        }
        _ => return Err(GroupError::Invalid.into()),
    }
    let mut linked = rows(
        db,
        "SELECT device_key,name FROM device_grants WHERE account=?1",
        [actor],
        |r| {
            let public_key = STANDARD.encode(r.get::<_, [u8; 32]>(0)?);
            Ok((public_key, r.get::<_, Option<String>>(1)?))
        },
    )?;
    linked.sort_unstable();
    let public_keys = linked.iter().map(|(key, _)| key.clone()).collect();
    let names = linked
        .into_iter()
        .filter_map(|(public_key, name)| {
            Some(DeviceName {
                public_key,
                name: name?,
            })
        })
        .collect();
    Ok(GroupReply::Devices {
        public_keys,
        names: Some(names),
        // The worker knows the codes.
        link: None,
    })
}

fn in_any_group(db: &Connection, account: &str) -> DbResult<()> {
    if !exists(db, "SELECT 1 FROM members WHERE code=?1", [account])? {
        return Err(GroupError::Forbidden.into());
    }
    Ok(())
}

/// Let a device act for the account, as the device `key` asks. False if it
/// could already.
fn grant(db: &Connection, account: &str, key: &[u8], device: &[u8; 32]) -> DbResult<bool> {
    if device == key || code::encode(device) == account {
        return Err(GroupError::Invalid.into());
    }
    if linked(db, account, device)? {
        return Ok(false);
    }
    capacity(
        db,
        "SELECT count(*) FROM device_grants WHERE account=?1",
        [account],
        MAX_DEVICES,
    )?;
    db.execute(
        "INSERT INTO device_grants(account,device_key) VALUES(?1,?2)",
        params![account, device],
    )?;
    Ok(true)
}

fn linked(db: &Connection, account: &str, device: &[u8; 32]) -> DbResult<bool> {
    exists(
        db,
        "SELECT 1 FROM device_grants WHERE account=?1 AND device_key=?2",
        params![account, device],
    )
}

/// The account that this signer may link devices to.
fn may_link(db: &Connection, signer: &Signer) -> DbResult<String> {
    let account = principal(
        db,
        &code::encode(&signer.key),
        &signer.key,
        signer.acting_for.as_deref(),
        &GroupCommand::IssueDeviceLink,
    )?;
    in_any_group(db, &account)?;
    Ok(account)
}

/// Link a device that sent a code of the `issuer`. One that has access already
/// gets the same answer, and without a new name it keeps its last one.
fn link_by_code(
    db: &Connection,
    issuer: &Signer,
    device: &[u8; 32],
    name: &str,
) -> DbResult<GroupReply> {
    let account = may_link(db, issuer)?;
    if *device != issuer.key && code::encode(device) == account {
        // This device had the account until a recovery replaced it. `Invalid`
        // would tell it that the code is its own.
        return Err(GroupError::Forbidden.into());
    }
    grant(db, &account, &issuer.key, device)?;
    let name = clarity_protocol::profile::shareable(name);
    if !name.is_empty() {
        db.execute(
            "UPDATE device_grants SET name=?3 WHERE account=?1 AND device_key=?2",
            params![account, device, name],
        )?;
    }
    let owner = profile::current(db, &account)?;
    Ok(GroupReply::DeviceLinked {
        public_key: issuer.account(),
        name: (!owner.is_empty()).then_some(owner),
    })
}

/// What the codes for devices need. The `issuer` is the device that made one.
impl Store {
    /// Whether the issuer may link devices, and `device` is still one of them.
    pub(super) fn check_link(
        &self,
        issuer: &Signer,
        device: Option<&[u8; 32]>,
    ) -> Result<(), GroupError> {
        let account = may_link(&self.0, issuer)?;
        if let Some(device) = device
            && !linked(&self.0, &account, device)?
        {
            return Err(GroupError::Forbidden);
        }
        Ok(())
    }

    pub(super) fn link_by_code(
        &mut self,
        issuer: &Signer,
        device: &[u8; 32],
        name: &str,
    ) -> Result<GroupReply, GroupError> {
        let tx = self
            .0
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(Failure::from)?;
        let reply = link_by_code(&tx, issuer, device, name)?;
        tx.commit().map_err(Failure::from)?;
        Ok(reply)
    }
}

// Don't expose SQL, paths, codes or credentials through errors or logs.
#[derive(Debug)]
struct Failure(GroupError);
type DbResult<T> = Result<T, Failure>;

impl From<GroupError> for Failure {
    fn from(value: GroupError) -> Self {
        Self(value)
    }
}
impl From<Failure> for GroupError {
    fn from(value: Failure) -> Self {
        value.0
    }
}
impl From<rusqlite::Error> for Failure {
    fn from(error: rusqlite::Error) -> Self {
        match error.sqlite_error().map(|e| e.extended_code.get()) {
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
        name: Some(row.get(4)?),
        role,
        blocked: row.get(3)?,
        online: false,
        voice_channel_id: None,
    })
}

fn role(db: &Connection, group: &str, actor: &str) -> DbResult<GroupRole> {
    db.query_row(
        "SELECT code,code=owner,moderator,0,'' FROM members JOIN groups ON id=group_id
         WHERE group_id=?1 AND code=?2 AND NOT EXISTS (SELECT 1 FROM direct_spaces WHERE id=?1)",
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
        "SELECT count(*) FROM members WHERE code=?1 AND NOT EXISTS (SELECT 1 FROM direct_spaces WHERE id=members.group_id)",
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
    device: Option<&[u8]>,
    key: &[u8],
    command: GroupCommand,
    now: i64,
) -> DbResult<Option<(String, String)>> {
    use GroupCommand::*;
    match command {
        EditMessage { .. }
        | DeleteMessage { .. }
        | MarkRead { .. }
        | History { .. }
        | SearchMessages { .. }
        | React { .. }
        | SetReaction { .. }
        | PostMessage { .. }
        | JoinVoice { .. }
        | RefreshVoice
        | LeaveVoice => {
            return Err(GroupError::Invalid.into());
        }
        SetNotifications {
            group_id,
            channel_id,
            mode,
        } => messages::set_notifications(
            db,
            &group_id,
            &channel_id,
            actor,
            &code::encode(key),
            mode,
        )?,
        RequestDirect { group_id, code } => direct::request(db, actor, key, &group_id, &code)?,
        AcceptDirect { id } => direct::accept(db, actor, key, &id)?,
        EndDirect { id } => direct::end(db, actor, &code::encode(key), &id, now)?,
        EraseArchive { id } => direct::erase(db, actor, &code::encode(key), &id)?,
        DismissDirect { id } => direct::dismiss(db, actor, &code::encode(key), &id)?,
        List => (),
        SetProfile { name } => profile::set(db, actor, &name)?,
        SetPresence {
            group_id,
            visible,
            include_voice,
        } => {
            role(db, &group_id, actor)?;
            if visible {
                db.execute(
                    "INSERT INTO roster_consent(group_id,account,signer,signer_code,include_voice)
                    VALUES(?1,?2,?3,?4,?5) ON CONFLICT(group_id,account,signer)
                    DO UPDATE SET include_voice=excluded.include_voice",
                    params![
                        group_id,
                        actor,
                        key,
                        code::encode(key),
                        include_voice.unwrap_or(false)
                    ],
                )?;
            } else {
                db.execute(
                    "DELETE FROM roster_consent WHERE group_id=?1 AND account=?2 AND signer=?3",
                    params![group_id, actor, key],
                )?;
            }
        }
        Block { .. }
        | Unblock { .. }
        | ListBlocks
        | IssueRecovery
        | Recover { .. }
        | ListDevices
        | LinkDevice { .. }
        | IssueDeviceLink
        | RedeemDeviceLink { .. }
        | RevokeDevice { .. } => {
            return Err(GroupError::Invalid.into());
        }
        Create { name: title } => {
            capacity(
                db,
                "SELECT count(*) FROM groups WHERE NOT EXISTS (SELECT 1 FROM direct_spaces WHERE id=groups.id)",
                [],
                MAX_GROUPS,
            )?;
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
                "INSERT INTO invites(id,group_id,issuer,digest,expires_at,device_key) VALUES(?1,?2,?3,?4,?5,?6)",
                params![
                    invite_id,
                    group_id,
                    actor,
                    Sha256::digest(token.as_bytes()).as_slice(),
                    expiry,
                    device
                ],
            )?;
            return Ok(Some((invite_id, token)));
        }
        Redeem { token } => {
            let digest = typed_digest(&token);
            let group: String = db
                .query_row(
                    "SELECT group_id FROM invites WHERE digest=?1 AND expires_at>?2",
                    params![digest.as_ref(), now],
                    |r| r.get(0),
                )
                .optional()?
                .ok_or(GroupError::InvalidInvite)?;
            if exists(
                db,
                "SELECT 1 FROM bans WHERE group_id=?1 AND code IN (?2, ?3)",
                params![group, actor, device.map(code::encode)],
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
            db.execute("DELETE FROM invites WHERE digest=?1", [digest.as_ref()])?;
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
            "INSERT INTO bans(group_id,code,name)
             VALUES(?1,?2,(SELECT name FROM profiles WHERE account=?2))",
            [group, target],
        )?;
        db.execute(
            "DELETE FROM invites WHERE group_id=?1 AND device_key=(
                SELECT public_key FROM identities WHERE code=?2
            )",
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

fn snapshot(
    db: &Connection,
    actor: &str,
    signer: &str,
    key: &[u8],
    now: i64,
    online: &Online,
) -> DbResult<Vec<GroupSnapshot>> {
    let memberships = rows(
        db,
        "SELECT id,name,code=owner OR moderator FROM groups JOIN members ON id=group_id
         WHERE code=?1 AND NOT EXISTS (SELECT 1 FROM direct_spaces WHERE id=groups.id) AND NOT EXISTS (SELECT 1 FROM bans WHERE bans.group_id=groups.id AND bans.code=?2)
         ORDER BY groups.rowid",
        [actor, signer],
        |r| Ok((r.get::<_, String>(0)?, r.get(1)?, r.get::<_, bool>(2)?)),
    )?;
    let mut groups = Vec::with_capacity(memberships.len());
    let mut latest = online.alerts.as_ref().map(|_| messages::Latest::new());
    for (id, name, can_manage) in memberships {
        let mut channels = rows(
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
                    unread: None,
                    mentions: None,
                    alert_revision: None,
                    activity: None,
                    notification_mode: None,
                })
            },
        )?;
        for channel in &mut channels {
            if channel.kind == ChannelKind::Text {
                messages::decorate(db, channel, actor, signer, latest.as_mut())?;
            }
        }
        let mut members = rows(
            db,
            "SELECT code,code=owner,moderator,
                EXISTS(SELECT 1 FROM blocks WHERE account=?2 AND target=members.code),
                coalesce((SELECT name FROM profiles WHERE account=members.code),'')
             FROM members JOIN groups ON id=group_id
             WHERE group_id=?1 ORDER BY members.rowid",
            [id.as_str(), actor],
            member,
        )?;
        let consent = db.query_row(
            "SELECT include_voice FROM roster_consent WHERE group_id=?1 AND account=?2 AND signer=?3",
            params![id, actor, key], |row| row.get::<_,bool>(0)
        ).optional()?;
        // A block on either account or physical signer hides the pair. Only
        // consent for this group can contribute to its projected online bit.
        let mut roster = db.prepare_cached("SELECT account,signer,include_voice FROM roster_consent c
            WHERE group_id=?1
            AND NOT EXISTS(SELECT 1 FROM blocks b WHERE b.account IN (?2,?3) AND b.target IN (c.account,c.signer_code))
            AND NOT EXISTS(SELECT 1 FROM blocks b WHERE b.account IN (c.account,c.signer_code) AND b.target IN (?2,?3))
            AND NOT EXISTS(SELECT 1 FROM bans WHERE group_id=?1 AND code=c.signer_code)")?;
        let mut consenting = roster.query(params![id, actor, signer])?;
        while let Some(row) = consenting.next()? {
            let account = row.get::<_, String>(0)?;
            let signer = row.get::<_, [u8; 32]>(1)?;
            let Some(member) = members.iter_mut().find(|m| m.code == account) else {
                continue;
            };
            member.online |= online.contains(&signer);
            if row.get::<_, bool>(2)?
                && let Some(location) = online.voice.get(&account)
                && location.group == id
                && location.signer == signer
                && channels
                    .iter()
                    .any(|c| c.kind == ChannelKind::Voice && c.id == location.channel)
            {
                member.online = true;
                member.voice_channel_id = Some(location.channel.clone());
            }
        }
        let mut group = GroupSnapshot {
            direct: None,
            voice_enabled: None,
            media: None,
            show_presence: consent.is_some(),
            show_voice: consent,
            id,
            name,
            channels,
            members,
            bans: vec![],
            ban_names: None,
            invites: vec![],
            gifs: None,
        };
        if can_manage {
            group.bans = rows(
                db,
                "SELECT code FROM bans WHERE group_id=?1 ORDER BY code",
                [&group.id],
                |r| r.get(0),
            )?;
            group.ban_names = Some(profile::kept(
                db,
                "SELECT code,name FROM bans WHERE group_id=?1 AND name IS NOT NULL ORDER BY code",
                [&group.id],
            )?);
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
    direct::append(db, actor, signer, &mut groups, latest.as_mut())?;
    if let (Some(ticket), Some(latest)) = (&online.alerts, latest) {
        ticket.project(&mut groups, &latest);
    }
    Ok(groups)
}

#[cfg(test)]
mod tests {
    mod messages;
    use super::*;
    use GroupCommand::*;

    fn identity(n: u8) -> String {
        code::encode(&[n; 32])
    }

    fn key(n: u8) -> String {
        STANDARD.encode([n; 32])
    }

    fn link(n: u8) -> GroupCommand {
        LinkDevice { public_key: key(n) }
    }

    impl Store {
        fn delegated(
            &mut self,
            n: u8,
            root: u8,
            command: GroupCommand,
        ) -> Result<GroupReply, GroupError> {
            self.execute_as(
                &identity(n),
                &[n; 32],
                Some(&key(root)),
                command,
                100,
                &Online::default(),
            )
            .map(|commit| commit.reply)
        }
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

    #[tokio::test]
    async fn failed_eviction_retires_the_room_even_after_cleanup_removes_every_seat() {
        use super::super::voice::{Session, Voice};
        use base64::engine::general_purpose::URL_SAFE_NO_PAD;
        use std::sync::Arc;
        use std::time::Duration;

        let mut db = Store::memory();
        let group_id = db.create();
        db.add(2, &group_id);
        db.add(3, &group_id);
        let channel_id = db
            .groups(1)
            .pop()
            .unwrap()
            .channels
            .into_iter()
            .find(|c| c.kind == ChannelKind::Voice)
            .unwrap()
            .id;
        // A private listener that accepts no RPCs simulates a stalled control plane.
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let hub = Voice::new(
            listener.local_addr().unwrap(),
            "test".into(),
            "a".repeat(32),
            Arc::new(clarity_core::TurnCredentialService::new(
                clarity_core::TurnConfig {
                    urls: vec!["turn:relay.test:3478".into()],
                    shared_secret: "secret".to_owned().into(),
                    credential_ttl: time::Duration::seconds(20),
                },
            )),
        )
        .unwrap();
        let join = |db: &Store, n| {
            let GroupReply::VoiceJoined { token, .. } = hub.join(
                db,
                Session::new(),
                [n; 32],
                None,
                JoinVoice {
                    group_id: group_id.clone(),
                    channel_id: channel_id.clone(),
                },
                &tokio::runtime::Handle::current(),
            )?
            else {
                panic!("expected ticket")
            };
            let payload = URL_SAFE_NO_PAD
                .decode(token.split('.').nth(1).unwrap())
                .unwrap();
            let claims: serde_json::Value = serde_json::from_slice(&payload).unwrap();
            Ok((claims["video"]["room"].as_str().unwrap().to_owned(), token))
        };
        let (old, owner) = join(&db, 1).unwrap();
        let (lease, _) = hub.authorize(&owner).unwrap();
        let (room, guest) = join(&db, 2).unwrap();
        assert_eq!(room, old);
        let (revoked, _) = hub.authorize(&guest).unwrap();
        db.act(
            1,
            Ban {
                group_id: group_id.clone(),
                code: identity(2),
            },
        )
        .unwrap();
        hub.revalidate(&db);
        assert!(revoked.is_cancelled());
        assert!(!lease.is_cancelled());
        assert_eq!(hub.unconfirmed_evictions(), 0);
        assert_eq!(join(&db, 3), Err(GroupError::Unavailable));
        tokio::time::timeout(Duration::from_secs(5), lease.cancelled())
            .await
            .unwrap();
        assert!(hub.roster().is_empty());
        assert_eq!(hub.unconfirmed_evictions(), 1);
        hub.shutdown().await;
        assert_eq!(hub.tasks(), 0);
        assert_eq!(hub.unconfirmed_evictions(), 2);
        assert_ne!(join(&db, 3).unwrap().0, old);
        assert!(join(&db, 2).is_err());
    }

    #[tokio::test]
    async fn voice_grants_require_current_membership_and_die_with_the_signing_device() {
        use super::super::voice::{Session, Voice};
        let mut db = Store::memory();
        let id = db.create();
        let channels = db.groups(1).pop().unwrap().channels;
        let channel = |kind| JoinVoice {
            group_id: id.clone(),
            channel_id: channels.iter().find(|c| c.kind == kind).unwrap().id.clone(),
        };
        let hub = Voice::new(
            "127.0.0.1:1".parse().unwrap(),
            "test".into(),
            "a".repeat(32),
            std::sync::Arc::new(clarity_core::TurnCredentialService::new(
                clarity_core::TurnConfig {
                    urls: vec!["turn:relay.test:3478".into()],
                    shared_secret: "secret".to_owned().into(),
                    credential_ttl: time::Duration::seconds(20),
                },
            )),
        )
        .unwrap();
        let session = Session::new();
        let join = |db: &Store, session: &Session, n, root: Option<u8>| {
            hub.join(
                db,
                session.clone(),
                [n; 32],
                root.map(key),
                channel(ChannelKind::Voice),
                &tokio::runtime::Handle::current(),
            )
        };
        assert!(join(&db, &session, 2, None).is_err());
        db.add(2, &id);
        assert_eq!(
            db.voice_member(&[2; 32], None, &channel(ChannelKind::Text)),
            Err(GroupError::NotFound)
        );
        db.act(2, link(3)).unwrap();
        let GroupReply::VoiceJoined {
            token,
            ice: Some(initial),
            server_timestamp: Some(_),
            ..
        } = join(&db, &session, 3, Some(2)).unwrap()
        else {
            panic!()
        };
        let renew = |db: &Store, source: &Session| hub.refresh(db, source, &[3; 32], Some(&key(2)));
        assert_eq!(renew(&db, &session), Err(GroupError::Forbidden));
        assert!(hub.authorize("unexpected").is_none());
        assert!(hub.roster().is_empty(), "unclaimed seats stay private");
        let (lease, _) = hub.authorize(&token).unwrap();
        assert_eq!(hub.roster()[&identity(2)].signer, [3; 32]);
        assert_eq!(renew(&db, &Session::new()), Err(GroupError::Forbidden));
        assert_eq!(
            hub.refresh(&db, &session, &[3; 32], None),
            Err(GroupError::Forbidden)
        );
        assert_eq!(
            hub.refresh(&db, &session, &[4; 32], Some(&key(2))),
            Err(GroupError::Forbidden)
        );
        let GroupReply::VoiceRefreshed { ice, .. } = renew(&db, &session).unwrap() else {
            panic!()
        };
        let first = &initial.ice_servers[0];
        let fresh = &ice.ice_servers[0];
        assert!(fresh.credential.is_some());
        assert_eq!(fresh.urls, first.urls);
        assert_eq!(
            fresh
                .username
                .as_deref()
                .unwrap()
                .split_once(':')
                .unwrap()
                .1,
            first
                .username
                .as_deref()
                .unwrap()
                .split_once(':')
                .unwrap()
                .1
        );
        assert!(hub.authorize(&token).is_none());
        let listener = Session::new();
        join(&db, &listener, 1, None).unwrap();
        db.add(4, &id);
        db.act(2, RevokeDevice { public_key: key(3) }).unwrap();
        assert_eq!(renew(&db, &session), Err(GroupError::Forbidden));
        hub.revalidate(&db);
        assert!(!hub.roster().contains_key(&identity(2)));
        // Even another authorized member cannot enter a room that still
        // has an unconfirmed eviction. Emptying it creates a new generation.
        assert_eq!(
            join(&db, &Session::new(), 4, None),
            Err(GroupError::Unavailable)
        );
        hub.leave(&listener);
        assert!(lease.is_cancelled() && session.end.is_cancelled());
        assert!(join(&db, &Session::new(), 3, Some(2)).is_err());

        let first = Session::new();
        let second = Session::new();
        join(&db, &first, 1, None).unwrap();
        let GroupReply::VoiceJoined { token, .. } = join(&db, &second, 2, None).unwrap() else {
            panic!()
        };
        db.act(1, Block { code: identity(2) }).unwrap();
        hub.revalidate(&db);
        assert!(first.end.is_cancelled() && second.end.is_cancelled());
        assert!(hub.authorize(&token).is_none());
        join(&db, &Session::new(), 2, None).unwrap();
        assert!(join(&db, &Session::new(), 1, None).is_err());
        db.act(
            1,
            Ban {
                group_id: id.clone(),
                code: identity(2),
            },
        )
        .unwrap();
        hub.revalidate(&db);
        assert!(join(&db, &Session::new(), 2, None).is_err());
        join(&db, &Session::new(), 1, None).unwrap();
    }

    #[test]
    fn voice_roster_requires_same_account_device_group_and_bidirectional_visibility() {
        let mut db = Store::memory();
        let group = db.create();
        let other = db.create();
        db.add(2, &group);
        db.add(2, &other);
        db.add(3, &other); // The signing identity can also set its own blocks.
        db.act(2, link(3)).unwrap();
        let channel = db
            .groups(1)
            .into_iter()
            .find(|g| g.id == group)
            .unwrap()
            .channels
            .into_iter()
            .find(|c| c.kind == ChannelKind::Voice)
            .unwrap()
            .id;
        let mut live = Online::default();
        live.voice.insert(
            identity(2),
            super::super::voice::Location {
                group: group.clone(),
                channel: channel.clone(),
                signer: [3; 32],
            },
        );
        let listed = |db: &mut Store, live: &Online| {
            let GroupReply::Snapshot { groups } = db
                .execute_as(&identity(1), &[1; 32], None, List, 100, live)
                .unwrap()
                .reply
            else {
                panic!()
            };
            groups
                .into_iter()
                .flat_map(|g| g.members)
                .filter_map(|m| m.voice_channel_id)
                .collect::<Vec<_>>()
        };
        let opt = |id: &str, include_voice| SetPresence {
            group_id: id.to_owned(),
            visible: true,
            include_voice,
        };
        db.act(2, opt(&group, Some(true))).unwrap();
        db.delegated(3, 2, opt(&other, Some(true))).unwrap();
        db.delegated(3, 2, opt(&group, None)).unwrap();
        assert!(listed(&mut db, &live).is_empty());
        db.delegated(3, 2, opt(&group, Some(true))).unwrap();
        assert_eq!(
            listed(&mut db, &live).as_slice(),
            std::slice::from_ref(&channel)
        );
        for (a, b) in [(1, 2), (2, 1), (1, 3), (3, 1)] {
            db.act(a, Block { code: identity(b) }).unwrap();
            assert!(listed(&mut db, &live).is_empty());
            db.act(a, Unblock { code: identity(b) }).unwrap();
            assert_eq!(
                listed(&mut db, &live).as_slice(),
                std::slice::from_ref(&channel)
            );
        }
        assert!(listed(&mut db, &Online::default()).is_empty());
        db.delegated(3, 2, opt(&group, Some(false))).unwrap();
        assert!(listed(&mut db, &live).is_empty());
        db.delegated(3, 2, opt(&group, Some(true))).unwrap();
        db.act(2, RevokeDevice { public_key: key(3) }).unwrap();
        assert!(listed(&mut db, &live).is_empty());
    }

    #[test]
    fn roster_consent_is_scoped_to_group_and_signer_and_respects_both_block_directions() {
        let mut db = Store::memory();
        let first = db.create();
        let second = db.create();
        db.add(2, &first);
        db.add(2, &second);
        let online = Online::default();
        let connected = online.enter([1; 32]);
        let visible = |db: &mut Store| {
            let reply = db
                .execute_as(&identity(2), &[2; 32], None, List, 100, &online)
                .unwrap()
                .reply;
            let GroupReply::Snapshot { groups } = reply else {
                panic!()
            };
            assert!(groups.iter().all(|g| !g.show_presence));
            groups
                .iter()
                .map(|g| g.members.iter().any(|m| m.online && m.code == identity(1)))
                .collect::<Vec<_>>()
        };
        let toggle = |visible| SetPresence {
            include_voice: None,
            group_id: first.clone(),
            visible,
        };
        assert_eq!(db.act(3, toggle(true)), Err(GroupError::Forbidden));
        assert_eq!(visible(&mut db), [false, false]);
        db.act(1, toggle(true)).unwrap();
        assert!(db.groups(1)[0].show_presence);
        assert_eq!(visible(&mut db), [true, false]);
        for (from, to) in [(1, 2), (2, 1)] {
            db.act(from, Block { code: identity(to) }).unwrap();
            assert_eq!(visible(&mut db), [false, false]);
            db.act(from, Unblock { code: identity(to) }).unwrap();
            assert_eq!(visible(&mut db), [true, false]);
        }
        drop(connected);
        assert_eq!(visible(&mut db), [false, false]);
        let _connected = online.enter([1; 32]);
        db.act(1, toggle(false)).unwrap();
        assert_eq!(visible(&mut db), [false, false]);
    }

    #[test]
    fn revoked_banned_or_recovered_signers_cannot_republish_old_consent() {
        let mut db = Store::memory();
        let id = db.create();
        db.add(2, &id);
        db.add(3, &id);
        db.act(1, link(2)).unwrap();
        let online = Online::default();
        let _connected = online.enter([2; 32]);
        let published = |db: &mut Store| {
            let reply = db
                .execute_as(&identity(3), &[3; 32], None, List, 100, &online)
                .unwrap()
                .reply;
            let GroupReply::Snapshot { groups } = reply else {
                panic!()
            };
            groups[0].members.iter().any(|m| m.online)
        };
        let enable = || SetPresence {
            include_voice: None,
            group_id: id.clone(),
            visible: true,
        };
        db.act(1, enable()).unwrap();
        assert!(!published(&mut db));
        db.delegated(2, 1, enable()).unwrap();
        assert!(published(&mut db));
        db.act(1, RevokeDevice { public_key: key(2) }).unwrap();
        db.act(1, link(2)).unwrap();
        assert!(!published(&mut db));
        db.delegated(2, 1, enable()).unwrap();
        db.act(
            1,
            Ban {
                group_id: id.clone(),
                code: identity(2),
            },
        )
        .unwrap();
        assert_eq!(db.delegated(2, 1, enable()), Err(GroupError::Forbidden));
        db.act(
            1,
            Unban {
                group_id: id.clone(),
                code: identity(2),
            },
        )
        .unwrap();
        assert!(!published(&mut db));
        let _primary = online.enter([1; 32]);
        assert!(published(&mut db));
        let GroupReply::RecoveryIssued { token } = db.act(1, IssueRecovery).unwrap() else {
            panic!()
        };
        db.act(4, Recover { token }).unwrap();
        assert!(!published(&mut db));
        db.act(3, enable()).unwrap();
        db.act(
            3,
            Leave {
                group_id: id.clone(),
            },
        )
        .unwrap();
        let token = match db
            .delegated(
                4,
                1,
                CreateInvite {
                    group_id: id,
                    ttl_seconds: 60,
                },
            )
            .unwrap()
        {
            GroupReply::InviteCreated { token, .. } => token,
            _ => panic!(),
        };
        db.act(3, Redeem { token }).unwrap();
        assert!(!db.groups(3)[0].show_presence);
    }

    #[test]
    fn a_code_typed_with_capitals_or_pasted_with_spaces_still_works() {
        let mut db = Store::memory();
        let id = db.create();
        let token = db.invite(1, &id);
        let typed = format!(" {}\n", token.to_uppercase());
        db.act(
            2,
            Redeem {
                token: typed.clone(),
            },
        )
        .unwrap();
        // It still works only once, however it is written.
        for token in [typed, token] {
            assert_eq!(db.act(3, Redeem { token }), Err(GroupError::InvalidInvite));
        }
        let GroupReply::RecoveryIssued { token } = db.act(1, IssueRecovery).unwrap() else {
            panic!()
        };
        let token = token.to_uppercase();
        let recovered = GroupReply::Recovered { public_key: key(1) };
        assert_eq!(db.act(2, Recover { token }), Ok(recovered));
    }

    #[test]
    fn recovery_replaces_only_account_authority_and_survives_restart() {
        let path = std::env::temp_dir().join(format!("clarity-{}.sqlite", Uuid::new_v4()));
        let mut db = Store::open(&path).unwrap();
        let id = db.create();
        db.add(2, &id);
        let before = db.act(1, List).unwrap();
        let own = db.act(2, List).unwrap();
        let invite = db.invite(1, &id);
        db.act(1, link(3)).unwrap();
        assert_eq!(
            db.delegated(3, 1, IssueRecovery),
            Err(GroupError::Forbidden)
        );
        let GroupReply::RecoveryIssued { token: old } = db.act(1, IssueRecovery).unwrap() else {
            panic!()
        };
        let GroupReply::RecoveryIssued { token } = db.act(1, IssueRecovery).unwrap() else {
            panic!()
        };
        assert_eq!(token.len(), 64);
        assert_eq!(
            db.act(2, Recover { token: old }),
            Err(GroupError::Forbidden)
        );
        let recover = Recover { token };
        assert_eq!(db.act(1, recover.clone()), Err(GroupError::Forbidden));
        assert_eq!(
            db.delegated(3, 1, recover.clone()),
            Err(GroupError::Forbidden)
        );
        assert_eq!(
            db.act(2, recover.clone()),
            Ok(GroupReply::Recovered { public_key: key(1) })
        );
        assert_eq!(db.act(2, List).unwrap(), own);
        assert_eq!(db.act(1, List), Err(GroupError::Forbidden));
        assert_eq!(db.delegated(3, 1, List), Err(GroupError::Forbidden));
        assert_eq!(
            db.act(4, Redeem { token: invite }),
            Err(GroupError::InvalidInvite)
        );
        drop(db);
        let mut db = Store::open(&path).unwrap();
        assert_eq!(db.act(1, IssueRecovery), Err(GroupError::Forbidden));
        assert_eq!(db.act(4, recover), Err(GroupError::Forbidden));
        assert_eq!(db.delegated(2, 1, List).unwrap(), before);
        assert_eq!(db.delegated(2, 1, link(1)), Err(GroupError::Invalid));
        db.delegated(2, 1, link(5)).unwrap();
        assert_eq!(db.delegated(5, 1, List).unwrap(), before);
        let GroupReply::RecoveryIssued { token } = db.delegated(2, 1, IssueRecovery).unwrap()
        else {
            panic!()
        };
        // The response was lost. After reconnecting, select the original
        // public key from the offline copy rather than reusing the secret.
        drop(
            db.act(
                6,
                Recover {
                    token: token.clone(),
                },
            )
            .unwrap(),
        );
        drop(db);
        let mut db = Store::open(&path).unwrap();
        assert_eq!(db.act(6, Recover { token }), Err(GroupError::Forbidden));
        assert_eq!(db.delegated(2, 1, List), Err(GroupError::Forbidden));
        assert_eq!(db.delegated(5, 1, List), Err(GroupError::Forbidden));
        assert_eq!(db.delegated(6, 1, List).unwrap(), before);
        db.delegated(6, 1, link(2)).unwrap();
        assert_eq!(db.delegated(2, 1, List).unwrap(), before);
        assert_eq!(
            db.delegated(2, 1, IssueRecovery),
            Err(GroupError::Forbidden)
        );
        db.delegated(6, 1, Delete { group_id: id }).unwrap();
        assert_eq!(db.delegated(6, 1, List), Err(GroupError::Forbidden));
        assert_eq!(db.delegated(2, 1, List), Err(GroupError::Forbidden));
        assert_eq!(
            db.0.query_row("SELECT count(*) FROM primary_replacements", [], |r| r
                .get::<_, i64>(0))
                .unwrap(),
            0
        );
        drop(db);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn banned_signer_cannot_recover_and_last_membership_retires_codes() {
        let mut db = Store::memory();
        assert_eq!(db.act(2, IssueRecovery), Err(GroupError::Forbidden));
        let id = db.create();
        db.add(2, &id);
        db.add(3, &id);
        let GroupReply::RecoveryIssued { token } = db.act(2, IssueRecovery).unwrap() else {
            panic!()
        };
        db.act(
            1,
            Ban {
                group_id: id.clone(),
                code: identity(3),
            },
        )
        .unwrap();
        assert_eq!(
            db.act(
                3,
                Recover {
                    token: token.clone()
                }
            ),
            Err(GroupError::Forbidden)
        );
        db.act(
            1,
            Ban {
                group_id: id,
                code: identity(2),
            },
        )
        .unwrap();
        assert_eq!(db.act(4, Recover { token }), Err(GroupError::Forbidden));
    }

    #[test]
    fn migration_never_expands_v5_presence_consent_to_voice() {
        let path = std::env::temp_dir().join(format!("clarity-{}.sqlite", Uuid::new_v4()));
        let mut db = Connection::open(&path).unwrap();
        let tx = db.transaction().unwrap();
        for migration in [
            include_str!("schema.sql"),
            include_str!("devices.sql"),
            include_str!("recovery.sql"),
            include_str!("blocks.sql"),
            include_str!("roster.sql"),
        ] {
            tx.execute_batch(migration).unwrap();
        }
        tx.execute(
            "INSERT INTO identities VALUES(?1,?2)",
            params![identity(1), [1u8; 32]],
        )
        .unwrap();
        tx.execute(
            "INSERT INTO groups VALUES('friends','Friends',?1)",
            [identity(1)],
        )
        .unwrap();
        tx.execute(
            "INSERT INTO members(group_id,code) VALUES('friends',?1)",
            [identity(1)],
        )
        .unwrap();
        tx.execute(
            "INSERT INTO roster_consent VALUES('friends',?1,?2,?1)",
            params![identity(1), [1u8; 32]],
        )
        .unwrap();
        tx.commit().unwrap();
        drop(db);
        let mut db = Store::open(&path).unwrap();
        let snapshot = db.groups(1).pop().unwrap();
        assert!(snapshot.show_presence);
        assert_eq!(snapshot.show_voice, Some(false));
        drop(db);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn migration_preserves_v1_groups_and_revoked_devices_stay_revoked_after_restart() {
        let path = std::env::temp_dir().join(format!("clarity-{}.sqlite", Uuid::new_v4()));
        let old = Store(Connection::open(&path).unwrap(), 1000);
        old.0.execute_batch(include_str!("schema.sql")).unwrap();
        let id = "existing".to_string();
        let tx = old.0.unchecked_transaction().unwrap();
        tx.execute(
            "INSERT INTO identities VALUES(?1,?2)",
            params![identity(1), [1u8; 32]],
        )
        .unwrap();
        tx.execute(
            "INSERT INTO groups VALUES(?1,'Existing',?2)",
            params![id, identity(1)],
        )
        .unwrap();
        tx.execute(
            "INSERT INTO members(group_id,code) VALUES(?1,?2)",
            params![id, identity(1)],
        )
        .unwrap();
        tx.commit().unwrap();
        let before = vec![GroupSnapshot {
            direct: None,
            voice_enabled: None,
            media: None,
            id: id.clone(),
            name: "Existing".into(),
            show_presence: false,
            show_voice: None,
            members: vec![GroupMember {
                code: identity(1),
                name: Some(String::new()),
                role: GroupRole::Owner,
                blocked: false,
                online: false,
                voice_channel_id: None,
            }],
            channels: vec![],
            bans: vec![],
            ban_names: Some(vec![]),
            invites: vec![],
            gifs: None,
        }];
        drop(old);

        let mut db = Store::open(&path).unwrap();
        assert_eq!(
            db.0.query_row("PRAGMA user_version", [], |r| r.get::<_, usize>(0))
                .unwrap(),
            MIGRATIONS.len()
        );
        assert_eq!(db.groups(1), before);
        assert_eq!(
            db.act(1, link(2)),
            Ok(GroupReply::Devices {
                public_keys: vec![key(2)],
                names: Some(vec![]),
                link: None,
            })
        );
        drop(db);

        let mut db = Store::open(&path).unwrap();
        assert_eq!(
            db.delegated(2, 1, List),
            Ok(GroupReply::Snapshot { groups: before })
        );
        assert!(db.groups(2).is_empty());
        let primary = db.invite(1, &id);
        let GroupReply::InviteCreated { token, .. } = db
            .delegated(
                2,
                1,
                CreateInvite {
                    group_id: id,
                    ttl_seconds: 60,
                },
            )
            .unwrap()
        else {
            panic!()
        };
        assert_eq!(
            db.act(1, RevokeDevice { public_key: key(2) }),
            Ok(GroupReply::Devices {
                public_keys: vec![],
                names: Some(vec![]),
                link: None,
            })
        );
        assert_eq!(db.delegated(2, 1, List), Err(GroupError::Forbidden));
        drop(db);
        let mut db = Store::open(&path).unwrap();
        assert_eq!(db.delegated(2, 1, List), Err(GroupError::Forbidden));
        assert_eq!(db.act(3, Redeem { token }), Err(GroupError::InvalidInvite));
        db.act(3, Redeem { token: primary }).unwrap();
        drop(db);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn grants_do_not_chain_or_survive_the_last_membership_even_with_a_ban_pin() {
        let mut db = Store::memory();
        let id = db.create();
        db.add(2, &id);
        db.act(1, link(2)).unwrap();
        db.act(2, link(3)).unwrap();
        assert_eq!(db.delegated(3, 1, List), Err(GroupError::Forbidden));
        for command in [
            link(4),
            IssueDeviceLink,
            RedeemDeviceLink {
                code: "K7QM4RTX9P".into(),
                name: None,
            },
            ListDevices,
            RevokeDevice { public_key: key(2) },
            Create {
                name: "Shadow".into(),
            },
        ] {
            assert_eq!(db.delegated(2, 1, command), Err(GroupError::Forbidden));
        }
        let rename = Rename {
            group_id: id.clone(),
            name: "New title".into(),
        };
        assert_eq!(db.act(2, rename.clone()), Err(GroupError::Forbidden));
        assert_eq!(
            db.delegated(3, 2, rename.clone()),
            Err(GroupError::Forbidden)
        );
        db.delegated(2, 1, rename).unwrap();
        db.act(
            1,
            Ban {
                group_id: id.clone(),
                code: identity(2),
            },
        )
        .unwrap();
        db.act(
            1,
            Unban {
                group_id: id.clone(),
                code: identity(2),
            },
        )
        .unwrap();
        db.add(2, &id);
        assert_eq!(db.delegated(3, 2, List), Err(GroupError::Forbidden));
    }

    #[test]
    fn banned_signer_cannot_read_unban_or_redeem_through_a_valid_grant() {
        let mut db = Store::memory();
        let id = db.create();
        db.add(2, &id);
        db.act(1, link(2)).unwrap();
        let GroupReply::InviteCreated {
            token: outstanding, ..
        } = db
            .delegated(
                2,
                1,
                CreateInvite {
                    group_id: id.clone(),
                    ttl_seconds: 300,
                },
            )
            .unwrap()
        else {
            panic!()
        };
        db.act(
            1,
            Ban {
                group_id: id.clone(),
                code: identity(2),
            },
        )
        .unwrap();
        assert_eq!(
            db.act(3, Redeem { token: outstanding }),
            Err(GroupError::InvalidInvite)
        );
        assert_eq!(
            db.delegated(2, 1, List),
            Ok(GroupReply::Snapshot { groups: vec![] })
        );
        assert_eq!(
            db.delegated(
                2,
                1,
                Unban {
                    group_id: id.clone(),
                    code: identity(2)
                }
            ),
            Err(GroupError::Forbidden)
        );
        let token = db.invite(1, &id);
        assert_eq!(
            db.delegated(2, 1, Redeem { token }),
            Err(GroupError::Forbidden)
        );
        assert_eq!(db.groups(1).len(), 1);
    }

    #[test]
    fn block_projection_is_private_and_an_unreadable_policy_rolls_back_new_blocks() {
        let mut db = Store::memory();
        let id = db.create();
        db.add(2, &id);
        db.act(1, Block { code: identity(2) }).unwrap();
        assert!(
            db.groups(1)[0]
                .members
                .iter()
                .any(|m| m.code == identity(2) && m.blocked)
        );
        assert!(!db.groups(2)[0].members.iter().any(|m| m.blocked));
        // SQLite accepts invalid UTF-8 cast to TEXT. Force a failure reading
        // another account's row when constructing the policy for presence.
        db.0.execute(
            "INSERT INTO blocks(account,target) VALUES(?1,CAST(x'ff313233343536373839303132' AS TEXT))",
            [identity(2)],
        )
        .unwrap();
        assert_eq!(
            db.act(1, Block { code: identity(3) }),
            Err(GroupError::Unavailable)
        );
        assert_eq!(
            db.act(1, ListBlocks),
            Ok(GroupReply::Blocks {
                codes: vec![identity(2)],
                names: Some(vec![]),
            })
        );
    }

    #[test]
    fn blocks_are_private_bounded_and_scoped_to_the_selected_identity() {
        let mut db = Store::memory();
        db.create();
        db.act(1, link(2)).unwrap();
        assert_eq!(
            db.act(1, Block { code: identity(1) }),
            Err(GroupError::Invalid)
        );
        assert_eq!(
            db.act(2, Block { code: identity(1) }),
            Err(GroupError::Forbidden)
        );
        for n in 3..67 {
            db.delegated(2, 1, Block { code: identity(n) }).unwrap();
        }
        assert_eq!(db.blocks().unwrap().len(), 64);
        assert_eq!(
            db.act(2, ListBlocks),
            Ok(GroupReply::Blocks {
                codes: vec![],
                names: Some(vec![]),
            })
        );
        assert_eq!(
            db.act(1, Block { code: identity(67) }),
            Err(GroupError::LimitReached)
        );
        db.act(1, Block { code: identity(3) }).unwrap();
        db.act(1, Unblock { code: identity(3) }).unwrap();
        db.act(1, Block { code: identity(67) }).unwrap();
        assert_eq!(db.blocks().unwrap().len(), 64);
    }

    #[test]
    fn grants_require_a_member_and_distinct_well_formed_bounded_keys() {
        let mut db = Store::memory();
        assert_eq!(db.act(1, link(2)), Err(GroupError::Forbidden));
        db.create();
        assert_eq!(db.act(1, link(1)), Err(GroupError::Invalid));
        for public_key in ["?".to_string(), STANDARD.encode([2; 31])] {
            assert_eq!(
                db.act(1, LinkDevice { public_key }),
                Err(GroupError::Invalid)
            );
        }
        let mut keys = vec![];
        for n in 2..=9 {
            db.act(1, link(n)).unwrap();
            keys.push(key(n));
        }
        keys.sort();
        assert_eq!(
            db.act(1, ListDevices),
            Ok(GroupReply::Devices {
                public_keys: keys,
                names: Some(vec![]),
                link: None,
            })
        );
        assert_eq!(db.act(1, link(2)), Err(GroupError::Conflict));
        assert_eq!(db.act(1, link(10)), Err(GroupError::LimitReached));
        assert_eq!(
            db.act(
                1,
                RevokeDevice {
                    public_key: key(10)
                }
            ),
            Err(GroupError::NotFound)
        );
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
        db.0.execute_batch(&format!("PRAGMA user_version={}", MIGRATIONS.len() + 1))
            .unwrap();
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
    fn an_invitation_tells_a_full_group_from_somebody_in_too_many() {
        let mut db = Store::memory();
        let id = db.create();
        for n in 2..=MAX_MEMBERS as u8 {
            db.add(n, &id);
        }
        let token = db.invite(1, &id);
        let redeem = Redeem {
            token: token.clone(),
        };
        let shown = |db: &Store| {
            let preview = db.preview(&token, 100).unwrap();
            assert_eq!(preview.id, id);
            (preview.members, preview.full)
        };
        assert_eq!(db.act(33, redeem.clone()), Err(GroupError::LimitReached));
        assert_eq!(shown(&db), (32, true));
        let group_id = id.clone();
        db.act(2, Leave { group_id }).unwrap();
        for _ in 0..MAX_MEMBERSHIPS {
            let name = "Another".into();
            db.act(33, Create { name }).unwrap();
        }
        assert_eq!(db.act(33, redeem.clone()), Err(GroupError::LimitReached));
        assert_eq!(shown(&db), (31, false));
        db.act(34, redeem).unwrap();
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
