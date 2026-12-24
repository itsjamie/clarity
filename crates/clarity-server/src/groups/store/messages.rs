//! The caller holds the same transaction from principal verification through
//! commit. Never expose sequence numbers, physical signers or other nonces.
use super::{DbResult, direct, exists, rows};
use clarity_protocol::{
    ChannelMessage, GroupChannel, GroupCommand, GroupError, GroupReply, NotificationMode, Reaction,
    ReactionCount, ReplyPreview, ReplyTarget, code,
};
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
               WHERE account IN (?3,?4) AND target IN (m.author,m.signer,m.editor))
           AND NOT EXISTS (SELECT 1 FROM blocks
               WHERE account IN (m.author,m.signer,m.editor) AND target IN (?3,?4)) ",
            $tail
        )
    };
}

fn reader(
    db: &Connection,
    channel: &str,
    actor: &str,
) -> rusqlite::Result<(i64, NotificationMode)> {
    let mut query = db.prepare_cached(
        "SELECT through_sequence, notification_mode FROM channel_reads
         WHERE channel=?1 AND account=?2",
    )?;
    let result = query
        .query_row([channel, actor], |row| {
            let mode = match row.get::<_, String>(1)?.as_str() {
                "all" => NotificationMode::All,
                "mentions" => NotificationMode::Mentions,
                "muted" => NotificationMode::Muted,
                _ => return Err(rusqlite::Error::InvalidQuery),
            };
            Ok((row.get(0)?, mode))
        })
        .optional()?;
    Ok(result.unwrap_or((0, NotificationMode::All)))
}

pub(super) fn set_notifications(
    db: &Connection,
    group: &str,
    channel: &str,
    actor: &str,
    signer: &str,
    mode: NotificationMode,
) -> DbResult<()> {
    authorize(db, group, channel, actor, signer, direct::Access::Write)?;
    let value = match mode {
        NotificationMode::All => "all",
        NotificationMode::Mentions => "mentions",
        NotificationMode::Muted => "muted",
    };
    db.execute(
        "INSERT INTO channel_reads(channel,group_id,account,through_sequence,notification_mode)
         VALUES(?1,?2,?3,0,?4) ON CONFLICT(channel,account) DO UPDATE
         SET notification_mode=excluded.notification_mode",
        [channel, group, actor, value],
    )?;
    Ok(())
}

// Restrict syntax to a full standalone friend code. Normalizing arbitrary
// fragments could turn URLs, email addresses or prose into notifications.
fn targets(body: &str) -> impl Iterator<Item = String> + '_ {
    body.split(|ch: char| !ch.is_alphanumeric() && !matches!(ch, '@' | '-' | '_' | '/' | '#'))
        .filter_map(|token| {
            let raw = token.strip_prefix('@')?;
            if raw.len() != 13 {
                return None;
            }
            let normalized = code::normalize(raw)?;
            raw.eq_ignore_ascii_case(&normalized).then_some(normalized)
        })
}

fn index_mentions(db: &Connection, sequence: i64, body: &str) -> rusqlite::Result<()> {
    let mut insert = db.prepare_cached(
        "INSERT INTO mentions(sequence,account,group_id,channel)
        SELECT m.sequence,p.code,c.group_id,c.id FROM channel_messages m
        JOIN channels c ON c.id=m.channel JOIN members p ON p.group_id=c.group_id
        WHERE m.sequence=?1 AND p.code=?2 AND p.code<>m.author
        ON CONFLICT(sequence,account) DO NOTHING",
    )?;
    for target in targets(body) {
        insert.execute(params![sequence, target])?;
    }
    Ok(())
}

pub(super) type Latest = std::collections::HashMap<String, i64>;

pub(super) fn decorate(
    db: &Connection,
    item: &mut GroupChannel,
    actor: &str,
    signer: &str,
    latest: Option<&mut Latest>,
) -> rusqlite::Result<()> {
    let channel = &item.id;
    let (through, mode) = reader(db, channel, actor)?;
    item.notification_mode = Some(mode);
    // Count from newest to oldest so even a full badge includes the
    // latest visible sequence. Keep the sequence inside the server.
    let badge = |r: &rusqlite::Row<'_>| Ok((r.get::<_, u32>(0)?, r.get::<_, i64>(1)?));
    let (unread, last_post) = db.prepare_cached(visible!(
            "SELECT count(*), coalesce(max(sequence),0) FROM (SELECT m.sequence FROM channel_messages m
         WHERE channel=?1 AND sequence>?2 AND deleted=0 AND author<>?3",
            "ORDER BY m.sequence DESC LIMIT 100)"
        ))?
        .query_row(params![channel, through, actor, signer], badge)?;
    item.unread = Some(unread);
    // A mention can be older than the first 100 unread posts. Count it
    // independently via the per-reader index, using the same block filter.
    let mut mentions = db.prepare_cached(visible!(
        "SELECT count(*), coalesce(max(sequence),0) FROM (SELECT t.sequence FROM mentions t
         JOIN channel_messages m ON m.sequence=t.sequence
         WHERE t.channel=?1 AND t.sequence>?2 AND t.account=?3 AND m.deleted=0",
        "ORDER BY t.sequence DESC LIMIT 100)"
    ))?;
    let (count, last_mention) =
        mentions.query_row(params![channel, through, actor, signer], badge)?;
    item.mentions = Some(count);
    if let Some(latest) = latest {
        let sequence = match mode {
            NotificationMode::All => last_post,
            NotificationMode::Mentions => last_mention,
            NotificationMode::Muted => return Ok(()),
        };
        latest.insert(channel.clone(), sequence);
    }
    Ok(())
}

pub(super) fn cursor(
    db: &Connection,
    channel: &str,
    id: &str,
    actor: &str,
    signer: &str,
) -> DbResult<i64> {
    Ok(db
        .prepare_cached(visible!(
            "SELECT sequence FROM channel_messages m WHERE channel=?1 AND id=?2 AND deleted=0",
            ""
        ))?
        .query_row([channel, id, actor, signer], |r| r.get(0))
        .optional()?
        .ok_or(GroupError::NotFound)?)
}

/// Where a page was read from, even if that message was deleted since. Its
/// place in the order remains, and nothing about it is returned.
fn position(db: &Connection, channel: &str, id: &str, actor: &str, signer: &str) -> DbResult<i64> {
    Ok(db
        .prepare_cached(visible!(
            "SELECT sequence FROM channel_messages m WHERE channel=?1 AND id=?2",
            ""
        ))?
        .query_row([channel, id, actor, signer], |r| r.get(0))
        .optional()?
        .ok_or(GroupError::NotFound)?)
}

pub(super) fn validate_body(body: &str) -> DbResult<()> {
    if body.len() > 3072
        || body.trim().is_empty()
        || body
            .chars()
            .any(|c| c.is_control() && !matches!(c, '\n' | '\t'))
    {
        return Err(GroupError::Invalid.into());
    }
    Ok(())
}

enum Change {
    Edit(String),
    Delete,
}

// The immediate transaction serializes the version check and the write.
// Only the author may change a message, even for group administrators.
fn change_message(
    db: &Connection,
    channel: &str,
    actor: &str,
    signer: &str,
    id: &str,
    revision: u32,
    change: &Change,
) -> DbResult<()> {
    let (sequence, current, prior, deleted) = db
        .prepare_cached(visible!(
            "SELECT sequence,revision,body,deleted FROM channel_messages m
         WHERE channel=?1 AND id=?2 AND author=?3",
            ""
        ))?
        .query_row(params![channel, id, actor, signer], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, u32>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, bool>(3)?,
            ))
        })
        .optional()?
        .ok_or(GroupError::NotFound)?;
    let replay = revision.checked_add(1) == Some(current);
    if deleted {
        return if replay && matches!(change, Change::Delete) {
            Ok(())
        } else {
            Err(GroupError::NotFound.into())
        };
    }
    match change {
        Change::Edit(body) => {
            validate_body(body)?;
            if replay && body == &prior {
                return Ok(());
            }
            if current != revision || current >= u32::MAX - 1 {
                return Err(GroupError::Conflict.into());
            }
            if body != &prior {
                db.execute(
                    "UPDATE channel_messages SET body=?1,editor=?2,revision=revision+1
                            WHERE sequence=?3",
                    params![body, signer, sequence],
                )?;
                db.execute("DELETE FROM mentions WHERE sequence=?1", [sequence])?;
                index_mentions(db, sequence, body)?;
            }
        }
        Change::Delete => {
            if current != revision {
                return Err(GroupError::Conflict.into());
            }
            db.execute(
                "UPDATE channel_messages SET body='-',deleted=1,revision=revision+1
                        WHERE sequence=?1",
                [sequence],
            )?;
            db.execute("DELETE FROM mentions WHERE sequence=?1", [sequence])?;
        }
    }
    Ok(())
}

// One indexed lookup per reply, at most PAGE + 1. Never recurse into replies.
fn preview(
    db: &Connection,
    channel: &str,
    actor: &str,
    signer: &str,
    id: &str,
    revision: u32,
) -> rusqlite::Result<ReplyPreview> {
    let mut query = db.prepare_cached(visible!(
        "SELECT author,body FROM channel_messages m WHERE channel=?1 AND id=?2 AND deleted=0 AND revision=?5",
        ""
    ))?;
    let result = query
        .query_row(params![channel, id, actor, signer, revision], |r| {
            let body: String = r.get(1)?;
            let mut chars = body.split_whitespace().collect::<Vec<_>>().join(" ");
            if let Some((end, _)) = chars.char_indices().nth(120) {
                chars.truncate(end);
                chars.push('\u{2026}');
            }
            Ok(ReplyPreview::Visible {
                author: r.get(0)?,
                excerpt: chars,
            })
        })
        .optional()?;
    Ok(result.unwrap_or(ReplyPreview::Unavailable))
}

fn search_term(query: String) -> DbResult<String> {
    let term = query.trim();
    if term.is_empty()
        || query.len() > 512
        || term.chars().count() > 128
        || query.chars().any(char::is_control)
    {
        return Err(GroupError::Invalid.into());
    }

    Ok(term.to_owned())
}

const CHOICES: [(Reaction, &str); 5] = [
    (Reaction::Like, "like"),
    (Reaction::Love, "love"),
    (Reaction::Laugh, "laugh"),
    (Reaction::Celebrate, "celebrate"),
    (Reaction::Surprised, "surprised"),
];

struct ReactionWrite {
    id: String,
    revision: u32,
    reaction: Reaction,
    active: bool,
    before: Option<String>,
    query: Option<String>,
}

impl ReactionWrite {
    fn apply(
        &self,
        db: &Connection,
        group: &str,
        channel: &str,
        actor: &str,
        signer: &str,
    ) -> DbResult<()> {
        let mut lookup = db.prepare_cached(visible!(
            "SELECT sequence FROM channel_messages m WHERE channel=?1 AND id=?2 AND deleted=0 AND revision=?5",
            ""
        ))?;
        let sequence: i64 = lookup
            .query_row(
                params![channel, self.id, actor, signer, self.revision],
                |r| r.get(0),
            )
            .optional()?
            .ok_or(GroupError::NotFound)?;
        let choice = CHOICES
            .iter()
            .find(|(r, _)| *r == self.reaction)
            .ok_or(GroupError::Invalid)?
            .1;
        if self.active {
            db.execute(
                "INSERT INTO reactions(sequence,group_id,account,signer,choice)
                VALUES(?1,?2,?3,?4,?5) ON CONFLICT(sequence,account) DO UPDATE
                SET choice=excluded.choice, signer=excluded.signer WHERE choice<>excluded.choice",
                params![sequence, group, actor, signer, choice],
            )?;
        } else {
            db.execute(
                "DELETE FROM reactions WHERE sequence=?1 AND account=?2 AND choice=?3",
                params![sequence, actor, choice],
            )?;
        }
        Ok(())
    }
}

fn reactions(
    db: &Connection,
    sequence: i64,
    actor: &str,
    signer: &str,
) -> rusqlite::Result<Vec<ReactionCount>> {
    let sql = "SELECT choice,count(*),max(r.account=?2) FROM reactions r WHERE sequence=?1
        AND NOT EXISTS (SELECT 1 FROM blocks b WHERE b.account IN (?2,?3) AND b.target IN (r.account,r.signer))
        AND NOT EXISTS (SELECT 1 FROM blocks b WHERE b.account IN (r.account,r.signer) AND b.target IN (?2,?3))
        GROUP BY choice ORDER BY choice";
    rows(db, sql, params![sequence, actor, signer], |row| {
        let name: String = row.get(0)?;
        let reaction = CHOICES
            .iter()
            .find(|(_, key)| *key == name)
            .ok_or(rusqlite::Error::InvalidQuery)?
            .0;
        Ok(ReactionCount {
            reaction,
            count: row.get(1)?,
            mine: row.get(2)?,
        })
    })
}

enum Action {
    React(ReactionWrite),
    Change(String, u32, Change),
    Read(Option<String>),
    Search(Option<String>, String),
    Advance(String),
    Post(String, String, Option<ReplyTarget>),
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

pub(super) fn authorize(
    db: &Connection,
    group: &str,
    channel: &str,
    actor: &str,
    signer: &str,
    access: direct::Access,
) -> DbResult<()> {
    direct::authorize_history(db, group, actor, signer, access)?;
    if !exists(
        db,
        "SELECT 1 FROM channels WHERE id=?1 AND group_id=?2 AND kind='text'",
        [channel, group],
    )? {
        return Err(GroupError::NotFound.into());
    }
    Ok(())
}

pub(super) fn execute(
    db: &Connection,
    actor: &str,
    signer: &str,
    command: GroupCommand,
    now: i64,
    keep: usize,
    file: Option<&super::files::Upload>,
) -> DbResult<GroupReply> {
    let (group_id, channel_id, action) = match command {
        GroupCommand::EditMessage {
            group_id,
            channel_id,
            message_id,
            revision,
            body,
        } => (
            group_id,
            channel_id,
            Action::Change(message_id, revision, Change::Edit(body)),
        ),
        GroupCommand::DeleteMessage {
            group_id,
            channel_id,
            message_id,
            revision,
        } => (
            group_id,
            channel_id,
            Action::Change(message_id, revision, Change::Delete),
        ),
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
        GroupCommand::SetReaction {
            group_id,
            channel_id,
            message_id,
            revision,
            reaction,
            active,
            before,
            query,
        } => (
            group_id,
            channel_id,
            Action::React(ReactionWrite {
                id: message_id,
                revision,
                reaction,
                active,
                before,
                query: query.map(search_term).transpose()?,
            }),
        ),
        GroupCommand::SearchMessages {
            group_id,
            channel_id,
            before,
            query,
        } => (
            group_id,
            channel_id,
            Action::Search(before, search_term(query)?),
        ),
        GroupCommand::PostMessage {
            reply_to,
            group_id,
            channel_id,
            nonce,
            body,
        } => (group_id, channel_id, Action::Post(nonce, body, reply_to)),
        _ => return Err(GroupError::Invalid.into()),
    };
    let access = match action {
        Action::Read(_) | Action::Search(..) => direct::Access::Read,
        _ => direct::Access::Write,
    };
    authorize(db, &group_id, &channel_id, actor, signer, access)?;
    let mut reacted_from = None;
    let action = match action {
        Action::React(write) => {
            write.apply(db, &group_id, &channel_id, actor, signer)?;
            // Someone else deleting that message must not undo the reaction.
            if let Some(id) = &write.before {
                reacted_from = Some(position(db, &channel_id, id, actor, signer)?);
            }
            match write.query {
                Some(term) => Action::Search(write.before, term),
                None => Action::Read(write.before),
            }
        }
        other => other,
    };
    let upper = match &action {
        Action::Change(id, revision, change) => {
            change_message(db, &channel_id, actor, signer, id, *revision, change)?;
            i64::MAX
        }
        Action::Read(Some(id)) | Action::Search(Some(id), _) => match reacted_from {
            Some(sequence) => sequence,
            None => cursor(db, &channel_id, id, actor, signer)?,
        },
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
    let term = match &action {
        Action::Search(_, term) => Some(term.clone()),
        _ => None,
    };
    let ack = if let Action::Post(nonce, body, reply_to) = action {
        if !Uuid::parse_str(&nonce).is_ok_and(|id| {
            id.get_version_num() == 4
                && id.get_variant() == uuid::Variant::RFC4122
                && id.to_string() == nonce
        }) {
            return Err(GroupError::Invalid.into());
        }
        validate_body(&body)?;
        let parent = reply_to.as_ref().map(|t| t.id.as_str());
        let revision = reply_to.as_ref().map(|t| t.revision);
        if parent.is_some_and(|id| id.len() != 36 || Uuid::parse_str(id).is_err()) {
            return Err(GroupError::Invalid.into());
        }
        // Retries must never rewrite text, order, attribution or timestamp.
        let inserted = db.execute(
            "INSERT INTO channel_messages(id,channel,author,signer,nonce,body,sent_at,reply_id,reply_revision)
             VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9) ON CONFLICT(channel,author,nonce) DO NOTHING",
            params![
                Uuid::new_v4().to_string(),
                channel_id,
                actor,
                signer,
                nonce,
                body,
                now,
                parent,
                revision
            ],
        )?;
        if inserted == 0
            && !exists(
                db,
                "SELECT 1 FROM channel_messages WHERE channel=?1 AND author=?2 AND nonce=?3 AND deleted=0 AND revision=0 AND body=?4 AND reply_id IS ?5 AND reply_revision IS ?6",
                params![channel_id, actor, nonce, body, parent, revision],
            )?
        {
            return Err(GroupError::Conflict.into());
        }
        let inserted_id = db.last_insert_rowid();
        if inserted == 0 {
            let sequence: i64 = db.query_row(
                "SELECT sequence FROM channel_messages WHERE channel=?1 AND author=?2 AND nonce=?3",
                params![channel_id, actor, nonce],
                |row| row.get(0),
            )?;
            super::files::attach(db, sequence, actor, now, file, false)?;
        } else {
            // Validate only new sends. A lost acknowledgement remains replayable
            // after the target disappears. Failure rolls back the entire write.
            if let Some(target) = reply_to
                && matches!(
                    preview(db, &channel_id, actor, signer, &target.id, target.revision)?,
                    ReplyPreview::Unavailable
                )
            {
                return Err(GroupError::NotFound.into());
            }
            index_mentions(db, inserted_id, &body)?;
            // Files of the history this post pushes out no longer count.
            prune(db, &channel_id, keep)?;
            super::files::attach(db, inserted_id, actor, now, file, true)?;
        }
        Some(nonce)
    } else {
        None
    };

    let (through, _) = reader(db, &channel_id, actor)?;
    let archived = exists(db, "SELECT 1 FROM direct_archives WHERE id=?1", [&group_id])?;
    let mut messages = rows(
        db,
        visible!(
            "SELECT id,author,body,sent_at,sequence>?6 AND author<>?3,revision,
                   EXISTS (SELECT 1 FROM mentions t WHERE t.sequence=m.sequence AND t.account=?3),reply_id,reply_revision,sequence
                  FROM channel_messages AS m WHERE channel=?1 AND sequence<?2 AND deleted=0",
            "AND (?7 IS NULL OR instr(lower(m.body),lower(?7))>0) ORDER BY sequence DESC LIMIT ?5"
        ),
        params![channel_id, upper, actor, signer, PAGE + 1, through, term],
        |row| {
            Ok(ChannelMessage {
                attachment:super::files::metadata(db,row.get(9)?,now)?,
                reactions: Some(reactions(db, row.get(9)?, actor, signer)?),
                reply:row.get::<_,Option<String>>(7)?.map(|id|preview(db,&channel_id,actor,signer,&id,row.get(8)?)).transpose()?,
                id: row.get(0)?,
                author: row.get(1)?,
                body: row.get(2)?,
                sent_at: row.get(3)?,
                unread: (!archived).then_some(row.get(4)?),
                revision: (!archived).then_some(row.get(5)?),
                mentioned: (!archived).then_some(row.get(6)?),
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
