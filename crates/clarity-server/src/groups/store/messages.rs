//! The caller holds the same transaction from principal verification through
//! commit. Never expose sequence numbers, physical signers or other nonces.
use super::{DbResult, exists, role, rows};
use clarity_protocol::{ChannelMessage, GroupCommand, GroupError, GroupReply};
use rusqlite::{Connection, OptionalExtension, params};
use uuid::Uuid;

const PAGE: usize = 30;

pub(super) fn prune(db: &Connection, channel: &str, keep: usize) -> rusqlite::Result<()> {
    db.execute(
        "DELETE FROM channel_messages WHERE channel=?1 AND sequence <= (
           SELECT sequence FROM channel_messages WHERE channel=?1
           ORDER BY sequence DESC LIMIT 1 OFFSET ?2
         )",
        params![channel, keep],
    )?;
    Ok(())
}

pub(super) fn execute(
    db: &Connection,
    actor: &str,
    signer: &str,
    command: GroupCommand,
    now: i64,
    keep: usize,
) -> DbResult<GroupReply> {
    let (group_id, channel_id, before, post) = match command {
        GroupCommand::History {
            group_id,
            channel_id,
            before,
        } => (group_id, channel_id, before, None),
        GroupCommand::PostMessage {
            group_id,
            channel_id,
            nonce,
            body,
        } => (group_id, channel_id, None, Some((nonce, body))),
        _ => return Err(GroupError::Invalid.into()),
    };
    role(db, &group_id, actor)?;
    if !exists(
        db,
        "SELECT 1 FROM channels WHERE id=?1 AND group_id=?2 AND kind='text'",
        [&channel_id, &group_id],
    )? {
        return Err(GroupError::NotFound.into());
    }
    let ack = if let Some((nonce, body)) = post {
        if !Uuid::parse_str(&nonce).is_ok_and(|id| {
            id.get_version_num() == 4
                && id.get_variant() == uuid::Variant::RFC4122
                && id.to_string() == nonce
        }) || body.len() > 1500
            || body.trim().is_empty()
            || body
                .chars()
                .any(|c| c.is_control() && !matches!(c, '\n' | '\t'))
        {
            return Err(GroupError::Invalid.into());
        }
        // Retries must never rewrite text, order, attribution or timestamp.
        let inserted = db.execute(
            "INSERT INTO channel_messages(id,channel,author,signer,nonce,body,sent_at)
             VALUES(?1,?2,?3,?4,?5,?6,?7) ON CONFLICT(channel,author,nonce) DO NOTHING",
            params![
                Uuid::new_v4().to_string(),
                channel_id,
                actor,
                signer,
                nonce,
                body,
                now
            ],
        )?;
        if inserted == 0
            && !exists(
                db,
                "SELECT 1 FROM channel_messages WHERE channel=?1 AND author=?2 AND nonce=?3 AND body=?4",
                [&channel_id, actor, &nonce, &body],
            )?
        {
            return Err(GroupError::Conflict.into());
        }
        if inserted != 0 {
            prune(db, &channel_id, keep)?;
        }
        Some(nonce)
    } else {
        None
    };

    let upper = if let Some(id) = before {
        db.query_row(
            "SELECT sequence FROM channel_messages WHERE id=?1 AND channel=?2",
            [&id, &channel_id],
            |r| r.get::<_, i64>(0),
        )
        .optional()?
        .ok_or(GroupError::NotFound)?
    } else {
        i64::MAX
    };
    // Filter before LIMIT. Each side may be signing for a linked account.
    let mut messages = rows(
        db,
        "SELECT id,author,body,sent_at FROM channel_messages AS m
         WHERE channel=?1 AND sequence<?2
           AND NOT EXISTS (SELECT 1 FROM blocks
               WHERE account IN (?3,?4) AND target IN (m.author,m.signer))
           AND NOT EXISTS (SELECT 1 FROM blocks
               WHERE account IN (m.author,m.signer) AND target IN (?3,?4))
         ORDER BY sequence DESC LIMIT ?5",
        params![channel_id, upper, actor, signer, PAGE + 1],
        |row| {
            Ok(ChannelMessage {
                id: row.get(0)?,
                author: row.get(1)?,
                body: row.get(2)?,
                sent_at: row.get(3)?,
            })
        },
    )?;
    let has_older = messages.len() > PAGE;
    messages.truncate(PAGE);
    messages.reverse();
    Ok(GroupReply::Messages {
        group_id,
        channel_id,
        messages,
        has_older,
        ack,
    })
}
