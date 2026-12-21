//! Consent is scoped to the two authenticated accounts. Ordinary group
//! commands cannot manage the storage backing an accepted direct channel.
use super::*;
use clarity_protocol::{DirectConversation, DirectState};

fn blocked(
    db: &Connection,
    account: &str,
    signer: &str,
    peer: &str,
    other: &str,
) -> DbResult<bool> {
    exists(
        db,
        "SELECT 1 FROM blocks WHERE
        (account IN (?1,?2) AND target IN (?3,?4)) OR
        (account IN (?3,?4) AND target IN (?1,?2))",
        [account, signer, peer, other],
    )
}

pub(super) fn request(
    db: &Connection,
    actor: &str,
    key: &[u8],
    group: &str,
    peer: &str,
) -> DbResult<()> {
    role(db, group, actor)?;
    role(db, group, peer)?;
    let signer = code::encode(key);
    if actor == peer || blocked(db, actor, &signer, peer, peer)? {
        return Err(GroupError::Forbidden.into());
    }
    if exists(
        db,
        "SELECT 1 FROM direct_pairs WHERE first_code=min(?1,?2) AND second_code=max(?1,?2)
        UNION ALL SELECT 1 FROM direct_requests WHERE sender=?2 AND recipient=?1",
        [actor, peer],
    )? {
        return Err(GroupError::Conflict.into());
    }
    if exists(
        db,
        "SELECT 1 FROM direct_requests WHERE sender=?1 AND recipient=?2",
        [actor, peer],
    )? {
        return Ok(());
    }
    capacity(db, "SELECT count(*) FROM direct_requests", [], 1024)?;
    capacity(
        db,
        "SELECT count(*) FROM direct_requests WHERE sender=?1",
        [actor],
        16,
    )?;
    capacity(
        db,
        "SELECT count(*) FROM direct_requests WHERE recipient=?1",
        [peer],
        32,
    )?;
    db.execute(
        "INSERT INTO direct_requests(id,source,sender,recipient,signer,signing_key)
        VALUES(?1,?2,?3,?4,?5,?6)",
        params![Uuid::new_v4().to_string(), group, actor, peer, signer, key],
    )?;
    Ok(())
}

pub(super) fn dismiss(db: &Connection, actor: &str, id: &str) -> DbResult<()> {
    require_found(db.execute(
        "DELETE FROM direct_requests WHERE id=?1 AND ?2 IN (sender,recipient)",
        [id, actor],
    )?)
}

pub(super) fn accept(db: &Connection, actor: &str, key: &[u8], id: &str) -> DbResult<()> {
    let signer = code::encode(key);
    let (sender, origin) = db
        .query_row(
            "SELECT sender,signer FROM direct_requests r
        WHERE id=?1 AND recipient=?2 AND NOT EXISTS(
            SELECT 1 FROM bans WHERE group_id=r.source AND code IN (?3,r.signer))",
            [id, actor, &signer],
            |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
        )
        .optional()?
        .ok_or(GroupError::NotFound)?;
    if blocked(db, actor, &signer, &sender, &origin)? {
        return Err(GroupError::Forbidden.into());
    }
    capacity(db, "SELECT count(*) FROM direct_pairs", [], 1024)?;
    for member in [actor, sender.as_str()] {
        capacity(
            db,
            "SELECT count(*) FROM direct_pairs WHERE first_code=?1 OR second_code=?1",
            [member],
            64,
        )?;
    }
    dismiss(db, actor, id)?;
    db.execute(
        "INSERT INTO groups(id,name,owner) VALUES(?1,'Direct messages',?2)",
        [id, actor],
    )?;
    db.execute(
        "INSERT INTO members(group_id,code) VALUES(?1,?2),(?1,?3)",
        [id, actor, &sender],
    )?;
    db.execute(
        "INSERT INTO direct_pairs(id,first_code,second_code) VALUES(?1,min(?2,?3),max(?2,?3))",
        [id, actor, &sender],
    )?;
    add_channel(db, id, "messages", ChannelKind::Text)
}

// Share one access check between the roster and every message command.
// Nonmembers fail even if they obtained an ID from another client.
pub(super) fn authorize_history(
    db: &Connection,
    group: &str,
    actor: &str,
    signer: &str,
) -> DbResult<()> {
    let peer = db
        .prepare_cached(
            "SELECT CASE WHEN first_code=?2 THEN second_code ELSE first_code END
        FROM direct_pairs WHERE id=?1 AND ?2 IN (first_code,second_code)",
        )?
        .query_row([group, actor], |r| r.get::<_, String>(0))
        .optional()?;
    match peer {
        None => role(db, group, actor).map(|_| ()),
        Some(peer) if blocked(db, actor, signer, &peer, &peer)? => {
            Err(GroupError::Forbidden.into())
        }
        Some(_) => Ok(()),
    }
}

fn entry(
    id: String,
    peer: String,
    state: DirectState,
    channels: Vec<GroupChannel>,
) -> GroupSnapshot {
    GroupSnapshot {
        id,
        name: "Direct messages".into(),
        direct: Some(DirectConversation { peer, state }),
        voice_enabled: None,
        show_presence: false,
        show_voice: None,
        channels,
        members: vec![],
        invites: vec![],
        bans: vec![],
    }
}

pub(super) fn append(
    db: &Connection,
    actor: &str,
    signer: &str,
    out: &mut Vec<GroupSnapshot>,
) -> DbResult<()> {
    let mut pending = db.prepare_cached(
        "SELECT id,sender,recipient,signer FROM direct_requests r
        WHERE (sender=?1 OR recipient=?1)
        AND NOT EXISTS(SELECT 1 FROM bans WHERE group_id=r.source AND code IN (?2,r.signer))
        ORDER BY rowid",
    )?;
    let mut rows = pending.query([actor, signer])?;
    while let Some(row) = rows.next()? {
        let sender: String = row.get(1)?;
        let recipient: String = row.get(2)?;
        let origin: String = row.get(3)?;
        let (state, peer, other) = if sender == actor {
            (DirectState::Outgoing, recipient, None)
        } else {
            (DirectState::Incoming, sender, Some(origin))
        };
        if !blocked(db, actor, signer, &peer, other.as_deref().unwrap_or(&peer))? {
            out.push(entry(row.get(0)?, peer, state, vec![]));
        }
    }
    let mut active = db.prepare_cached(
        "SELECT d.id,CASE WHEN first_code=?1 THEN second_code ELSE first_code END,c.id
        FROM direct_pairs d JOIN channels c ON c.group_id=d.id
        WHERE first_code=?1 OR second_code=?1 ORDER BY d.rowid",
    )?;
    let mut rows = active.query([actor])?;
    while let Some(row) = rows.next()? {
        let id: String = row.get(0)?;
        let peer: String = row.get(1)?;
        if blocked(db, actor, signer, &peer, &peer)? {
            continue;
        }
        let channel: String = row.get(2)?;
        let mut channel = GroupChannel {
            id: channel,
            name: "messages".into(),
            kind: ChannelKind::Text,
            unread: None,
            mentions: None,
            notification_mode: None,
        };
        messages::decorate(db, &mut channel, actor, signer)?;
        out.push(entry(id, peer, DirectState::Active, vec![channel]));
    }
    Ok(())
}
