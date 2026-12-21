//! The caller holds the same transaction from principal verification through
//! commit. Never expose sequence numbers, physical signers or other nonces.
use super::{DbResult, exists, role, rows};
use clarity_protocol::{ChannelMessage, GroupCommand, GroupError, GroupReply};
use rusqlite::{Connection, OptionalExtension, params};
use uuid::Uuid;

const PAGE: usize = 30;

// Keep cursor validation, badges and page visibility identical. All queries
// bind channel, range/cursor, selected account and physical signer in order.
macro_rules! visible {
    ($query:literal, $tail:literal) => {
        concat!(
            $query,
            "
           AND NOT EXISTS (SELECT 1 FROM blocks
               WHERE account IN (?3,?4) AND target IN (m.author,m.signer))
           AND NOT EXISTS (SELECT 1 FROM blocks
               WHERE account IN (m.author,m.signer) AND target IN (?3,?4)) ",
            $tail
        )
    };
}

fn position(db: &Connection, channel: &str, actor: &str) -> rusqlite::Result<i64> {
    Ok(db
        .prepare_cached(
            "SELECT through_sequence FROM channel_reads WHERE channel=?1 AND account=?2",
        )?
        .query_row([channel, actor], |r| r.get(0))
        .optional()?
        .unwrap_or(0))
}

pub(super) fn unread(
    db: &Connection,
    channel: &str,
    actor: &str,
    signer: &str,
) -> rusqlite::Result<u32> {
    let through = position(db, channel, actor)?;
    db.prepare_cached(visible!(
        "SELECT count(*) FROM (SELECT 1 FROM channel_messages m
         WHERE channel=?1 AND sequence>?2 AND author<>?3",
        "LIMIT 100)"
    ))?
    .query_row(params![channel, through, actor, signer], |r| r.get(0))
}

fn cursor(db: &Connection, channel: &str, id: &str, actor: &str, signer: &str) -> DbResult<i64> {
    Ok(db
        .prepare_cached(visible!(
            "SELECT sequence FROM channel_messages m WHERE channel=?1 AND id=?2",
            ""
        ))?
        .query_row([channel, id, actor, signer], |r| r.get(0))
        .optional()?
        .ok_or(GroupError::NotFound)?)
}

enum Action {
    Read(Option<String>),
    Advance(String),
    Post(String, String),
}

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
    let (group_id, channel_id, action) = match command {
        GroupCommand::MarkRead {
            group_id,
            channel_id,
            through,
        } => (group_id, channel_id, Action::Advance(through)),
        GroupCommand::History {
            group_id,
            channel_id,
            before,
        } => (group_id, channel_id, Action::Read(before)),
        GroupCommand::PostMessage {
            group_id,
            channel_id,
            nonce,
            body,
        } => (group_id, channel_id, Action::Post(nonce, body)),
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
    let upper = match &action {
        Action::Read(Some(id)) => cursor(db, &channel_id, id, actor, signer)?,
        Action::Advance(id) => {
            let sequence = cursor(db, &channel_id, id, actor, signer)?;
            db.execute(
                "INSERT INTO channel_reads(channel,group_id,account,through_sequence)
                 VALUES(?1,?2,?3,?4) ON CONFLICT(channel,account) DO UPDATE
                 SET through_sequence=excluded.through_sequence
                 WHERE excluded.through_sequence > through_sequence",
                params![channel_id, group_id, actor, sequence],
            )?;
            i64::MAX
        }
        _ => i64::MAX,
    };
    let ack = if let Action::Post(nonce, body) = action {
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

    let through = position(db, &channel_id, actor)?;
    let mut messages = rows(
        db,
        visible!(
            "SELECT id,author,body,sent_at,sequence>?6 AND author<>?3
                  FROM channel_messages AS m WHERE channel=?1 AND sequence<?2",
            "ORDER BY sequence DESC LIMIT ?5"
        ),
        params![channel_id, upper, actor, signer, PAGE + 1, through],
        |row| {
            Ok(ChannelMessage {
                id: row.get(0)?,
                author: row.get(1)?,
                body: row.get(2)?,
                sent_at: row.get(3)?,
                unread: Some(row.get(4)?),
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
