//! Consent is scoped to the two authenticated accounts. Ordinary group
//! commands cannot manage the storage backing an accepted direct channel.
use super::*;
use clarity_protocol::{DirectConversation, DirectState};

/// The account or its signer blocked the peer. Only this half of a block may
/// explain a refusal. The other half belongs to the person who set it.
fn blocked_by(db: &Connection, account: &str, signer: &str, peer: &str) -> DbResult<bool> {
    exists(
        db,
        "SELECT 1 FROM blocks WHERE account IN (?1,?2) AND target=?3",
        [account, signer, peer],
    )
}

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
    // A request to someone who blocked the caller waits unanswered. The
    // recipient cannot see it, and refusing it would disclose the block.
    if actor == peer || blocked_by(db, actor, &signer, peer)? {
        return Err(GroupError::Forbidden.into());
    }
    // The same holds for a block on the device that signed the peer's own
    // request. The caller cannot see that request, so a conflict would not
    // explain anything.
    let origin: Option<String> = db
        .query_row(
            "SELECT signer FROM direct_requests WHERE sender=?1 AND recipient=?2",
            [peer, actor],
            |r| r.get(0),
        )
        .optional()?;
    if let Some(origin) = &origin
        && blocked_by(db, actor, &signer, origin)?
    {
        return Err(GroupError::Forbidden.into());
    }
    if origin.is_some()
        || exists(
            db,
            "SELECT 1 FROM direct_pairs WHERE first_code=min(?1,?2) AND second_code=max(?1,?2)",
            [actor, peer],
        )?
    {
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
        "SELECT count(*) FROM direct_requests r WHERE recipient=?1 AND NOT EXISTS(
            SELECT 1 FROM blocks WHERE account=?1 AND target IN (r.sender,r.signer))",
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

pub(super) fn dismiss(db: &Connection, actor: &str, signer: &str, id: &str) -> DbResult<()> {
    // Recheck the signing device's visibility in this write transaction.
    // A cached ID can predate a block or a ban on just that device.
    if visible_requests(db, actor, signer, Some(id))?.is_empty() {
        return Err(GroupError::NotFound.into());
    }
    remove_request(db, actor, id)
}

fn remove_request(db: &Connection, actor: &str, id: &str) -> DbResult<()> {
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
    // Reserve space at acceptance so ending a DM never depends on an
    // available archive slot. Only the keeper consumes an archived slot.
    capacity(db, "SELECT count(*) FROM direct_spaces", [], 2048)?;
    capacity(db, "SELECT count(*) FROM direct_pairs", [], 1024)?;
    for member in [actor, sender.as_str()] {
        capacity(
            db,
            "SELECT count(*) FROM members m JOIN direct_spaces d ON d.id=m.group_id WHERE m.code=?1",
            [member],
            128,
        )?;
        capacity(
            db,
            "SELECT count(*) FROM direct_pairs WHERE first_code=?1 OR second_code=?1",
            [member],
            64,
        )?;
    }
    remove_request(db, actor, id)?;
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

fn active_peer(db: &Connection, id: &str, actor: &str) -> DbResult<Option<String>> {
    Ok(db
        .prepare_cached(
            "SELECT CASE WHEN first_code=?2 THEN second_code ELSE first_code END
         FROM direct_pairs WHERE id=?1 AND ?2 IN (first_code,second_code)",
        )?
        .query_row([id, actor], |r| r.get(0))
        .optional()?)
}

fn archive_peer(db: &Connection, id: &str, actor: &str) -> DbResult<Option<String>> {
    Ok(db
        .prepare_cached("SELECT peer FROM direct_archives WHERE id=?1 AND keeper=?2")?
        .query_row([id, actor], |r| r.get(0))
        .optional()?)
}

fn check_pair(db: &Connection, actor: &str, signer: &str, peer: &str) -> DbResult<()> {
    if blocked(db, actor, signer, peer, peer)? {
        return Err(GroupError::Forbidden.into());
    }
    Ok(())
}

pub(super) fn end(db: &Connection, actor: &str, signer: &str, id: &str, now: i64) -> DbResult<()> {
    let keeper = active_peer(db, id, actor)?.ok_or(GroupError::NotFound)?;
    check_pair(db, actor, signer, &keeper)?;
    // The original owner may be the one leaving. Move the internal group
    // reference before dropping their membership and associated grants.
    db.execute("UPDATE groups SET owner=?1 WHERE id=?2", [&keeper, id])?;
    require_found(db.execute("DELETE FROM direct_pairs WHERE id=?1", [id])?)?;
    db.execute(
        "INSERT INTO direct_archives(id,keeper,peer,ended_at,name)
         VALUES(?1,?2,?3,?4,(SELECT name FROM profiles WHERE account=?3))",
        params![id, keeper, actor, now],
    )?;
    require_found(db.execute(
        "DELETE FROM members WHERE group_id=?1 AND code=?2",
        [id, actor],
    )?)?;
    db.execute("DELETE FROM channel_reads WHERE group_id=?1", [id])?;
    db.execute("DELETE FROM mentions WHERE group_id=?1", [id])?;
    Ok(())
}

pub(super) fn erase(db: &Connection, actor: &str, signer: &str, id: &str) -> DbResult<()> {
    let peer = archive_peer(db, id, actor)?.ok_or(GroupError::NotFound)?;
    check_pair(db, actor, signer, &peer)?;
    require_found(db.execute("DELETE FROM groups WHERE id=?1", [id])?)
}

pub(super) enum Access {
    Read,
    Write,
}

pub(super) fn authorize_history(
    db: &Connection,
    group: &str,
    actor: &str,
    signer: &str,
    access: Access,
) -> DbResult<()> {
    if let Some(peer) = active_peer(db, group, actor)? {
        return check_pair(db, actor, signer, &peer);
    }
    if matches!(access, Access::Read)
        && let Some(peer) = archive_peer(db, group, actor)?
    {
        return check_pair(db, actor, signer, &peer);
    }
    role(db, group, actor).map(|_| ())
}

fn entry(
    id: String,
    peer: String,
    name: String,
    state: DirectState,
    channels: Vec<GroupChannel>,
) -> GroupSnapshot {
    GroupSnapshot {
        id,
        name: "Direct messages".into(),
        direct: Some(DirectConversation {
            peer,
            name: Some(name),
            state,
            ended_at: None,
        }),
        voice_enabled: None,
        media: None,
        show_presence: false,
        show_voice: None,
        channels,
        members: vec![],
        invites: vec![],
        gifs: None,
        bans: vec![],
        ban_names: None,
    }
}

fn visible_requests(
    db: &Connection,
    actor: &str,
    signer: &str,
    id: Option<&str>,
) -> DbResult<Vec<GroupSnapshot>> {
    let mut out = Vec::new();
    let mut pending = db.prepare_cached(
        "SELECT id,sender,recipient,signer FROM direct_requests r
        WHERE (sender=?1 OR recipient=?1) AND (?3 IS NULL OR id=?3)
        AND NOT EXISTS(SELECT 1 FROM bans WHERE group_id=r.source AND code IN (?2,r.signer))
        ORDER BY rowid",
    )?;
    let mut rows = pending.query(params![actor, signer, id])?;
    while let Some(row) = rows.next()? {
        let sender: String = row.get(1)?;
        let recipient: String = row.get(2)?;
        let origin: String = row.get(3)?;
        let (state, peer, hidden) = if sender == actor {
            let hidden = blocked_by(db, actor, signer, &recipient)?;
            (DirectState::Outgoing, recipient, hidden)
        } else {
            let hidden = blocked(db, actor, signer, &sender, &origin)?;
            (DirectState::Incoming, sender, hidden)
        };
        if !hidden {
            let name = profile::current(db, &peer)?;
            out.push(entry(row.get(0)?, peer, name, state, vec![]));
        }
    }
    Ok(out)
}

pub(super) fn append(
    db: &Connection,
    actor: &str,
    signer: &str,
    out: &mut Vec<GroupSnapshot>,
    mut latest: Option<&mut messages::Latest>,
) -> DbResult<()> {
    out.extend(visible_requests(db, actor, signer, None)?);
    let mut conversations = Vec::new();
    let mut active = db.prepare_cached(
        "SELECT d.id,CASE WHEN first_code=?1 THEN second_code ELSE first_code END,c.id
        FROM direct_pairs d JOIN channels c ON c.group_id=d.id
        WHERE first_code=?1 OR second_code=?1 ORDER BY d.rowid DESC",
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
            alert_revision: None,
            activity: None,
            notification_mode: None,
        };
        messages::decorate(db, &mut channel, actor, signer, latest.as_deref_mut())?;
        let last = messages::last_visible_post(db, &channel.id, actor, signer)?;
        let name = profile::current(db, &peer)?;
        conversations.push((
            std::cmp::Reverse(last),
            entry(id, peer, name, DirectState::Active, vec![channel]),
        ));
    }
    conversations.sort_by_key(|(last, _)| *last);
    out.extend(conversations.into_iter().map(|(_, group)| group));
    let mut archives = db.prepare_cached(
        "SELECT a.id,a.peer,a.ended_at,c.id,coalesce(a.name,'') FROM direct_archives a
         JOIN channels c ON c.group_id=a.id WHERE a.keeper=?1 ORDER BY a.rowid DESC",
    )?;
    let mut rows = archives.query([actor])?;
    while let Some(row) = rows.next()? {
        let peer: String = row.get(1)?;
        if blocked(db, actor, signer, &peer, &peer)? {
            continue;
        }
        let channel = GroupChannel {
            id: row.get(3)?,
            name: "messages".into(),
            kind: ChannelKind::Text,
            unread: None,
            mentions: None,
            alert_revision: None,
            activity: None,
            notification_mode: None,
        };
        let state = DirectState::Archived;
        let mut archive = entry(row.get(0)?, peer, row.get(4)?, state, vec![channel]);
        if let Some(dm) = &mut archive.direct {
            dm.ended_at = Some(row.get(2)?);
        }
        out.push(archive);
    }
    Ok(())
}
