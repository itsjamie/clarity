//! The caller holds the same transaction from principal verification through
//! commit. Never expose sequence numbers, physical signers or other nonces.
use super::{DbResult, Update, direct, exists, files, media, rows};
use clarity_protocol::{
    ChannelMessage, EmojiReaction, GroupChannel, GroupCommand, GroupError, GroupReply,
    NotificationMode, Reaction, ReactionCount, ReplyPreview, ReplyTarget, code, emoji,
};
use rusqlite::{Connection, OptionalExtension, params};
use std::collections::HashSet;
use uuid::Uuid;

const PAGE: usize = 30;
/// Different emoji under one message.
const MAX_EMOJI: usize = 20;

// No block, in either direction, between the reader and the other codes.
macro_rules! unblocked {
    ($reader:literal, $others:literal) => {
        concat!(
            "
           AND NOT EXISTS (SELECT 1 FROM blocks
               WHERE account IN (",
            $reader,
            ") AND target IN (",
            $others,
            "))
           AND NOT EXISTS (SELECT 1 FROM blocks
               WHERE account IN (",
            $others,
            ") AND target IN (",
            $reader,
            ")) "
        )
    };
}

// Keep cursor validation, badges and page visibility identical. All queries
// bind channel, range/cursor, selected account and physical signer in order.
macro_rules! visible {
    ($query:literal, $tail:literal) => {
        concat!(
            $query,
            unblocked!("?3,?4", "m.author,m.signer,m.editor"),
            $tail
        )
    };
}

/// Order DMs by the newest retained post this account and device can see.
/// Include read and own messages, independent of badge preferences.
pub(super) fn last_visible_post(
    db: &Connection,
    channel: &str,
    actor: &str,
    signer: &str,
) -> rusqlite::Result<i64> {
    db.prepare_cached(visible!(
        "SELECT coalesce(max(m.sequence),0) FROM channel_messages m
         WHERE channel=?1 AND m.sequence>?2 AND deleted=0",
        ""
    ))?
    .query_row(params![channel, 0, actor, signer], |row| row.get(0))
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

fn index_mentions(db: &Connection, sequence: i64, body: &str) -> rusqlite::Result<()> {
    let mut insert = db.prepare_cached(
        "INSERT INTO mentions(sequence,account,group_id,channel)
        SELECT m.sequence,p.code,c.group_id,c.id FROM channel_messages m
        JOIN channels c ON c.id=m.channel JOIN members p ON p.group_id=c.group_id
        WHERE m.sequence=?1 AND p.code=?2 AND p.code<>m.author
        ON CONFLICT(sequence,account) DO NOTHING",
    )?;
    for (_, target) in code::mentions(body) {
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

/// A client's own number for one message, so that it can send again after a
/// lost answer.
pub(super) fn validate_nonce(nonce: &str) -> DbResult<()> {
    if !Uuid::parse_str(nonce).is_ok_and(|id| {
        id.get_version_num() == 4
            && id.get_variant() == uuid::Variant::RFC4122
            && id.to_string() == nonce
    }) {
        return Err(GroupError::Invalid.into());
    }
    Ok(())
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

/// Everybody with a block between them and this message as it is now, or this
/// account or device.
fn hidden_from(
    db: &Connection,
    sequence: i64,
    account: &str,
    device: &str,
) -> rusqlite::Result<HashSet<String>> {
    db.prepare_cached(
        "WITH shown(code) AS (
             SELECT author FROM channel_messages WHERE sequence=?1
             UNION SELECT signer FROM channel_messages WHERE sequence=?1
             UNION SELECT editor FROM channel_messages WHERE sequence=?1
             UNION VALUES (?2),(?3))
         SELECT target FROM blocks WHERE account IN shown
         UNION SELECT account FROM blocks WHERE target IN shown",
    )?
    .query_map(params![sequence, account, device], |row| row.get(0))?
    .collect()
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
) -> DbResult<Vec<HashSet<String>>> {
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
            Ok(vec![])
        } else {
            Err(GroupError::NotFound.into())
        };
    }
    let mut hidden = vec![hidden_from(db, sequence, actor, actor)?];
    match change {
        Change::Edit(body) => {
            validate_body(body)?;
            if replay && body == &prior {
                return Ok(vec![]);
            }
            if current != revision || current >= u32::MAX - 1 {
                return Err(GroupError::Conflict.into());
            }
            if body == &prior {
                return Ok(vec![]);
            }
            db.execute(
                "UPDATE channel_messages SET body=?1,editor=?2,revision=revision+1
                        WHERE sequence=?3",
                params![body, signer, sequence],
            )?;
            db.execute("DELETE FROM mentions WHERE sequence=?1", [sequence])?;
            index_mentions(db, sequence, body)?;
            // Somebody can hide from the device that edits, or from the one
            // that did before.
            hidden.push(hidden_from(db, sequence, actor, actor)?);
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
    Ok(hidden)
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

/// A new message can only answer one that its sender sees in that version.
pub(super) fn validate_reply(
    db: &Connection,
    channel: &str,
    actor: &str,
    signer: &str,
    target: Option<&ReplyTarget>,
) -> DbResult<()> {
    if let Some(target) = target
        && matches!(
            preview(db, channel, actor, signer, &target.id, target.revision)?,
            ReplyPreview::Unavailable
        )
    {
        return Err(GroupError::NotFound.into());
    }
    Ok(())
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

/// In the order installed clients have always received them.
const CHOICES: [Reaction; 5] = [
    Reaction::Celebrate,
    Reaction::Laugh,
    Reaction::Like,
    Reaction::Love,
    Reaction::Surprised,
];

struct ReactionWrite {
    id: String,
    emoji: &'static str,
    active: bool,
    /// What the account takes back when it adds this one.
    replaces: Vec<&'static str>,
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
    ) -> DbResult<Vec<HashSet<String>>> {
        let sequence = cursor(db, channel, &self.id, actor, signer)?;
        // The devices of the reactions that go or come. Any device can take
        // back what another one of the account added.
        let mut devices = Vec::<String>::new();
        let mut take_back = db.prepare_cached(
            "DELETE FROM reactions WHERE sequence=?1 AND account=?2 AND emoji=?3 RETURNING signer",
        )?;
        let mut take_back = |emoji| {
            let gone = params![sequence, actor, emoji];
            take_back.query_row(gone, |row| row.get(0)).optional()
        };
        if self.active {
            for emoji in &self.replaces {
                devices.extend(take_back(emoji)?);
            }
            // Count what this person sees. A hidden reaction must neither use
            // up the room nor show itself by a refusal.
            let present = reactions(db, sequence, actor, signer)?;
            if present.len() >= MAX_EMOJI && present.iter().all(|r| r.emoji != self.emoji) {
                return Err(GroupError::LimitReached.into());
            }
            let added = db.execute(
                "INSERT INTO reactions(sequence,group_id,account,signer,emoji)
                 VALUES(?1,?2,?3,?4,?5) ON CONFLICT DO NOTHING",
                params![sequence, group, actor, signer, self.emoji],
            )?;
            if added > 0 {
                devices.push(signer.to_owned());
            }
        } else {
            devices.extend(take_back(&self.emoji)?);
        }
        let mut hidden = Vec::new();
        for device in &devices {
            hidden.push(hidden_from(db, sequence, actor, device)?);
        }
        Ok(hidden)
    }
}

/// The emoji this reader can see under a message, in the order of the oldest
/// reaction that still stands.
fn reactions(
    db: &Connection,
    sequence: i64,
    actor: &str,
    signer: &str,
) -> rusqlite::Result<Vec<EmojiReaction>> {
    let mut query = db.prepare_cached(concat!(
        "SELECT emoji,account FROM reactions r WHERE sequence=?1 AND (r.account=?2 OR (TRUE",
        unblocked!("?2,?3", "r.account,r.signer"),
        ")) ORDER BY id"
    ))?;
    let mut rows = query.query(params![sequence, actor, signer])?;
    let mut found = Vec::<EmojiReaction>::new();
    while let Some(row) = rows.next()? {
        let (emoji, account) = (row.get::<_, String>(0)?, row.get::<_, String>(1)?);
        match found.iter_mut().find(|r| r.emoji == emoji) {
            Some(reaction) => reaction.by.push(account),
            None => found.push(EmojiReaction {
                emoji,
                by: vec![account],
            }),
        }
    }
    // People who hide from each other can fill the room twice. A reader gets
    // no more than fits, and always their own.
    let late = found.split_off(found.len().min(MAX_EMOJI));
    let own = |reaction: &EmojiReaction| reaction.by.iter().any(|by| by == actor);
    found.extend(late.into_iter().filter(own));
    Ok(found)
}

/// The same reactions for clients that only know the five old choices.
fn choice_counts(reactions: &[EmojiReaction], actor: &str) -> Vec<ReactionCount> {
    let count = |reaction: Reaction| {
        let by = &reactions.iter().find(|r| r.emoji == reaction.emoji())?.by;
        Some(ReactionCount {
            reaction,
            count: by.len() as u32,
            mine: by.iter().any(|account| account == actor),
        })
    };
    CHOICES.into_iter().filter_map(count).collect()
}

/// What a post brings along besides its text.
#[derive(Clone, Copy)]
pub(super) enum Carried<'a> {
    Nothing,
    File(&'a files::Upload),
    Media(&'a media::Arrived),
}

impl Carried<'_> {
    /// Stores it with a new post. A repeated send must bring the same again.
    fn attach(
        self,
        db: &Connection,
        sequence: i64,
        actor: &str,
        now: i64,
        inserted: bool,
    ) -> DbResult<()> {
        match self {
            Self::File(file) => files::attach(db, sequence, actor, now, file, inserted),
            Self::Media(arrived) => media::attach(db, sequence, now, arrived, inserted),
            Self::Nothing => {
                if !inserted
                    && exists(
                        db,
                        "SELECT 1 FROM attachments WHERE sequence=?1
                         UNION ALL SELECT 1 FROM media WHERE sequence=?1",
                        [sequence],
                    )?
                {
                    return Err(GroupError::Conflict.into());
                }
                Ok(())
            }
        }
    }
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
    carried: Carried<'_>,
) -> DbResult<(GroupReply, Option<Update>)> {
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
        GroupCommand::React {
            group_id,
            channel_id,
            message_id,
            emoji,
            active,
            before,
            query,
        } => (
            group_id,
            channel_id,
            Action::React(ReactionWrite {
                id: message_id,
                emoji: emoji::find(&emoji).ok_or(GroupError::Invalid)?.text,
                active,
                replaces: vec![],
                before,
                query: query.map(search_term).transpose()?,
            }),
        ),
        // An installed client believes in one choice per person.
        GroupCommand::SetReaction {
            group_id,
            channel_id,
            message_id,
            revision: _,
            reaction,
            active,
            before,
            query,
        } => (
            group_id,
            channel_id,
            Action::React(ReactionWrite {
                id: message_id,
                emoji: reaction.emoji(),
                active,
                replaces: CHOICES
                    .into_iter()
                    .filter(|other| *other != reaction)
                    .map(Reaction::emoji)
                    .collect(),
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
    let mut hidden = Vec::new();
    let mut reacted_from = None;
    let action = match action {
        Action::React(write) => {
            hidden = write.apply(db, &group_id, &channel_id, actor, signer)?;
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
            hidden = change_message(db, &channel_id, actor, signer, id, *revision, change)?;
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
        validate_nonce(&nonce)?;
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
            carried.attach(db, sequence, actor, now, false)?;
        } else {
            // Validate only new sends. A lost acknowledgement remains replayable
            // after the target disappears. Failure rolls back the entire write.
            // Media was checked before its first byte. An edit of the target since
            // then is no reason to throw away what took minutes to send.
            if !matches!(carried, Carried::Media(_)) {
                validate_reply(db, &channel_id, actor, signer, reply_to.as_ref())?;
            }
            index_mentions(db, inserted_id, &body)?;
            // Files of the history this post pushes out no longer count.
            prune(db, &channel_id, keep)?;
            carried.attach(db, inserted_id, actor, now, true)?;
            hidden = vec![hidden_from(db, inserted_id, actor, actor)?];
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
            let reactions = reactions(db, row.get(9)?, actor, signer)?;
            Ok(ChannelMessage {
                attachment: files::metadata(db, row.get(9)?, now)?,
                media: media::metadata(db, row.get(9)?, now)?,
                reactions: Some(choice_counts(&reactions, actor)),
                emoji_reactions: Some(reactions),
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
    let update = (!hidden.is_empty()).then(|| Update {
        channels: vec![channel_id.clone()],
        by: actor.to_owned(),
        hidden_from: hidden,
    });
    let page = GroupReply::Messages {
        group_id,
        channel_id,
        messages,
        has_older,
        activity: None,
        ack,
    };
    Ok((page, update))
}
