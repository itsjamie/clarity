//! Voice messages and videos. They arrive, lie and go in parts, so that no
//! step keeps the database busy for long and nobody holds a whole file in
//! memory. media.sql describes the life of a row. Whatever is done for a
//! person is a transaction of its own that checks their device, their
//! membership and the blocks again.
use super::{DbResult, Failure, Store, Update, exists, files, messages};
use crate::groups::metadata::{Cleaner, Container};
use clarity_protocol::{
    FileAction, FileRequest, FileResponse, GroupCommand, GroupError, MAX_MEDIA_MILLISECONDS,
    MAX_MEDIA_SIDE, MAX_STILL_BYTES, MAX_WAVEFORM_BARS, MAX_WAVEFORM_LEVEL, Media, MediaKind,
};
use image::{ImageFormat, codecs::jpeg::JpegEncoder};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use std::time::Duration;

/// The most that one step writes or reads. The cleanup takes four at once.
pub(in crate::groups) const PART: usize = 256 * 1024;
pub(in crate::groups) const MAX_MEDIA: u32 = 50 * 1024 * 1024;
const ACCOUNT_LIMIT: i64 = 250 * 1024 * 1024;
const ACCOUNT_COUNT: i64 = 512;
const STILL_SIDE: u32 = 640;
// Enough for a frame of 2560 by 1440. Decoding it is what costs memory.
const STILL_PIXELS: u64 = 4_000_000;

/// Three minutes like any file, and the time that its size takes at 25 KB a
/// second.
pub(in crate::groups) fn time_for(size: u32) -> Duration {
    Duration::from_secs(180 + u64::from(size) / 25_000)
}

/// Who asks for what. The socket has proved the key.
pub(in crate::groups) struct Signed {
    pub(in crate::groups) key: [u8; 32],
    pub(in crate::groups) request: FileRequest,
}

/// An upload whose bytes have all come. Without an id it was taken for a
/// repeated send, and its bytes were only counted into the digest.
pub(in crate::groups) struct Arrived {
    pub(in crate::groups) id: Option<i64>,
    pub(in crate::groups) digest: [u8; 32],
}

pub(in crate::groups) fn container(name: &str) -> Result<Container, GroupError> {
    match files::ending(name)?.as_str() {
        "webm" => Ok(Container::WebM),
        "mp4" | "m4v" => Ok(Container::Mp4),
        "mov" => Ok(Container::Mov),
        _ => Err(GroupError::Invalid),
    }
}

/// The server's own small version of a still, always a JPEG.
pub(in crate::groups) fn still(sent: &[u8]) -> Result<Vec<u8>, GroupError> {
    let small = image::guess_format(sent)
        .ok()
        .filter(|format| matches!(format, ImageFormat::Png | ImageFormat::Jpeg))
        .and_then(|format| files::shrink(sent, format, STILL_PIXELS, STILL_SIDE))
        .ok_or(GroupError::Invalid)?
        .to_rgb8();
    // Only noise needs the second try, and even that fits into one part then.
    [80, 10]
        .into_iter()
        .find_map(|quality| {
            let mut out = vec![];
            JpegEncoder::new_with_quality(&mut out, quality)
                .encode_image(&small)
                .ok()?;
            (out.len() <= PART).then_some(out)
        })
        .ok_or(GroupError::Invalid)
}

/// Length, size and waveform are what the sender says. They are only shown,
/// so they only need bounds that keep a page small and every app safe.
fn check(action: &FileAction) -> DbResult<()> {
    let FileAction::UploadMedia {
        nonce,
        body,
        reply_to: _,
        kind,
        name,
        size,
        milliseconds,
        width,
        height,
        waveform,
        poster,
    } = action
    else {
        return Err(GroupError::Invalid.into());
    };
    messages::validate_nonce(nonce)?;
    messages::validate_body(body)?;
    let container = container(name)?;
    let sides = [width, height];
    let fits = match kind {
        MediaKind::Voice => {
            let bars = waveform.as_deref().unwrap_or_default();
            container == Container::WebM
                && sides.iter().all(|side| side.is_none())
                && *poster == 0
                && bars.len() <= MAX_WAVEFORM_BARS
                && bars.iter().all(|bar| *bar <= MAX_WAVEFORM_LEVEL)
        }
        MediaKind::Video => {
            width.is_some() == height.is_some()
                && sides
                    .into_iter()
                    .flatten()
                    .all(|side| (1..=MAX_MEDIA_SIDE).contains(side))
                && *poster <= MAX_STILL_BYTES
                && waveform.is_none()
        }
    };
    if !fits
        || !(1..=MAX_MEDIA).contains(size)
        || !(1..=MAX_MEDIA_MILLISECONDS).contains(milliseconds)
    {
        return Err(GroupError::Invalid.into());
    }
    Ok(())
}

impl Store {
    fn step<T>(
        &mut self,
        signed: &Signed,
        work: impl FnOnce(&Connection, &str, &str) -> DbResult<T>,
    ) -> Result<T, GroupError> {
        let run = || {
            let tx = self
                .0
                .transaction_with_behavior(TransactionBehavior::Immediate)?;
            let (actor, signer) = files::authorize(&tx, &signed.key, &signed.request)?;
            let result = work(&tx, &actor, &signer)?;
            tx.commit()?;
            Ok(result)
        };
        run().map_err(|failure: Failure| failure.0)
    }

    /// Checks an upload and keeps room for all of it, so that several at once
    /// cannot pass a limit together. None when a post has this nonce already.
    pub(in crate::groups) fn reserve_media(
        &mut self,
        signed: &Signed,
        total_limit: u64,
        now: i64,
    ) -> Result<Option<i64>, GroupError> {
        self.step(signed, |db, actor, signer| {
            check(&signed.request.action)?;
            let FileAction::UploadMedia {
                nonce,
                reply_to,
                kind,
                name,
                size,
                milliseconds,
                width,
                height,
                waveform,
                poster,
                ..
            } = &signed.request.action
            else {
                return Err(GroupError::Invalid.into());
            };
            let channel = &signed.request.channel_id;
            if exists(
                db,
                "SELECT 1 FROM channel_messages WHERE channel=?1 AND author=?2 AND nonce=?3",
                [channel, actor, nonce],
            )? {
                return Ok(None);
            }
            messages::validate_reply(db, channel, actor, signer, reply_to.as_ref())?;
            let (total, personal, owned): (i64, i64, i64) = db.query_row(
                "SELECT coalesce(sum(size+still),0),
                 coalesce(sum(size+still) FILTER (WHERE account=?1),0),
                 count(*) FILTER (WHERE account=?1)
                 FROM media WHERE size IS NOT NULL AND expires>?2",
                params![actor, now],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )?;
            // The server's own still can be larger than the one that comes.
            let still = if *poster > 0 { PART as i64 } else { 0 };
            let extra = i64::from(*size) + still;
            if owned >= ACCOUNT_COUNT || personal + extra > ACCOUNT_LIMIT {
                return Err(GroupError::AccountFull.into());
            }
            if total + extra > total_limit as i64 {
                return Err(GroupError::ServerFull.into());
            }
            db.execute(
                "INSERT INTO media(account,expires,kind,name,size,still,milliseconds,width,height,waveform)
                 VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10)",
                params![
                    actor,
                    // The socket gives up before this.
                    now + time_for(*size).as_secs() as i64 + 60,
                    match kind {
                        MediaKind::Voice => "voice",
                        MediaKind::Video => "video",
                    },
                    name,
                    size,
                    still,
                    milliseconds,
                    width,
                    height,
                    waveform.as_ref().filter(|bars| !bars.is_empty())
                ],
            )?;
            Ok(Some(db.last_insert_rowid()))
        })
    }

    /// Whether the sender of an upload could still begin it.
    pub(in crate::groups) fn may_send(&mut self, signed: &Signed) -> Result<(), GroupError> {
        self.step(signed, |_, _, _| Ok(()))
    }

    /// Adds the next part to an upload. Part 0 is the still.
    pub(in crate::groups) fn add_media_part(
        &mut self,
        signed: &Signed,
        id: i64,
        part: u32,
        bytes: &[u8],
        now: i64,
    ) -> Result<(), GroupError> {
        self.step(signed, |db, _, _| {
            let added = db.execute(
                "INSERT INTO media_parts(media,part,bytes)
                 SELECT id,?2,?3 FROM media WHERE id=?1 AND sequence IS NULL AND expires>?4",
                params![id, part, bytes, now],
            )?;
            if added == 0 {
                return Err(GroupError::Unavailable.into());
            }
            if part == 0 {
                db.execute(
                    "UPDATE media SET still=?2 WHERE id=?1",
                    params![id, bytes.len()],
                )?;
            }
            Ok(())
        })
    }

    /// Posts the message, unless an earlier send of the same has done it. Says
    /// what open conversations have to hear.
    pub(in crate::groups) fn publish_media(
        &mut self,
        signed: &Signed,
        arrived: &Arrived,
        now: i64,
    ) -> Result<Option<Update>, GroupError> {
        let keep = self.1;
        self.step(signed, |db, actor, signer| {
            let FileAction::UploadMedia {
                nonce,
                body,
                reply_to,
                ..
            } = &signed.request.action
            else {
                return Err(GroupError::Invalid.into());
            };
            let command = GroupCommand::PostMessage {
                group_id: signed.request.group_id.clone(),
                channel_id: signed.request.channel_id.clone(),
                nonce: nonce.clone(),
                body: body.clone(),
                reply_to: reply_to.clone(),
            };
            let carried = messages::Carried::Media(arrived);
            let (_, update) = messages::execute(db, actor, signer, command, now, keep, carried)?;
            Ok(update)
        })
    }

    /// One part of the media of a message that this person can see now.
    pub(in crate::groups) fn read_media_part(
        &mut self,
        signed: &Signed,
        part: u32,
        now: i64,
    ) -> Result<Vec<u8>, GroupError> {
        self.step(signed, |db, actor, signer| {
            let FileAction::Fetch { message_id, .. } = &signed.request.action else {
                return Err(GroupError::Invalid.into());
            };
            let channel = &signed.request.channel_id;
            let sequence = messages::cursor(db, channel, message_id, actor, signer)?;
            read_part(db, sequence, part, now)
        })
    }

    /// Gives an upload up, however it ended. One that was posted has a
    /// message by now and stays.
    pub(in crate::groups) fn drop_upload(&self, id: i64) -> rusqlite::Result<usize> {
        let sql = "UPDATE media SET expires=0 WHERE id=?1 AND sequence IS NULL";
        self.0.execute(sql, [id])
    }

    /// Nobody is sending any more when the server starts.
    pub(in crate::groups) fn drop_uploads(&self) -> rusqlite::Result<usize> {
        let sql = "UPDATE media SET expires=0 WHERE sequence IS NULL";
        self.0.execute(sql, [])
    }

    /// Takes away up to a megabyte that nobody may read any more. False when
    /// there was nothing to do.
    pub(in crate::groups) fn sweep_media(&mut self, now: i64) -> rusqlite::Result<bool> {
        let due = self
            .0
            .prepare_cached(
                "SELECT id FROM media WHERE size IS NOT NULL AND expires<=?1
                 ORDER BY expires LIMIT 1",
            )?
            .query_row([now], |r| r.get::<_, i64>(0))
            .optional()?;
        let Some(id) = due else {
            return Ok(false);
        };
        let tx = self
            .0
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        // A backup can fall between two steps. Zero tells it that parts are missing.
        tx.execute("UPDATE media SET expires=0 WHERE id=?1", [id])?;
        let removed = tx.execute(
            "DELETE FROM media_parts WHERE media=?1
             AND part IN (SELECT part FROM media_parts WHERE media=?1 LIMIT 4)",
            [id],
        )?;
        if removed < 4 {
            tx.execute("DELETE FROM media WHERE id=?1 AND sequence IS NULL", [id])?;
            tx.execute(
                "UPDATE media SET kind=NULL,name=NULL,size=NULL,still=NULL,milliseconds=NULL,
                 width=NULL,height=NULL,waveform=NULL,digest=NULL WHERE id=?1",
                [id],
            )?;
        }
        tx.commit()?;
        Ok(true)
    }
}

/// Hands the parts over to a new post, or compares a repeated send with the
/// one that is there.
pub(super) fn attach(
    db: &Connection,
    sequence: i64,
    now: i64,
    arrived: &Arrived,
    inserted: bool,
) -> DbResult<()> {
    if !inserted {
        return if exists(
            db,
            "SELECT 1 FROM media WHERE sequence=?1 AND digest=?2 AND expires>?3",
            params![sequence, arrived.digest, now],
        )? {
            Ok(())
        } else {
            Err(GroupError::Conflict.into())
        };
    }
    let posted = db.execute(
        "UPDATE media SET sequence=?1,digest=?2,expires=?3
         WHERE id=?4 AND sequence IS NULL AND expires>?5
         AND size+still=(SELECT sum(length(bytes)) FROM media_parts WHERE media=?4)",
        params![sequence, arrived.digest, now + files::TTL, arrived.id, now],
    )?;
    if posted == 0 {
        // Such as a repeated send whose first post went away meanwhile.
        return Err(GroupError::Unavailable.into());
    }
    Ok(())
}

fn kind(value: &str) -> rusqlite::Result<MediaKind> {
    match value {
        "voice" => Ok(MediaKind::Voice),
        "video" => Ok(MediaKind::Video),
        _ => Err(rusqlite::Error::InvalidQuery),
    }
}

pub(super) fn metadata(
    db: &Connection,
    sequence: i64,
    now: i64,
) -> rusqlite::Result<Option<Media>> {
    db.prepare_cached(
        "SELECT expires,kind,name,size,milliseconds,width,height,waveform,still
         FROM media WHERE sequence=?1",
    )?
    .query_row([sequence], |r| {
        if r.get::<_, i64>(0)? <= now {
            return Ok(Media::Expired);
        }
        Ok(Media::Available {
            kind: kind(r.get_ref(1)?.as_str()?)?,
            name: r.get(2)?,
            size: r.get(3)?,
            milliseconds: r.get(4)?,
            width: r.get(5)?,
            height: r.get(6)?,
            waveform: r.get(7)?,
            poster: r.get::<_, i64>(8)? > 0,
            expires_at: r.get(0)?,
        })
    })
    .optional()
}

fn read_part(db: &Connection, sequence: i64, part: u32, now: i64) -> DbResult<Vec<u8>> {
    db.prepare_cached(
        "SELECT p.bytes FROM media m JOIN media_parts p ON p.media=m.id
         WHERE m.sequence=?1 AND m.expires>?2 AND p.part=?3",
    )?
    .query_row(params![sequence, now, part], |r| r.get(0))
    .optional()?
    .ok_or(GroupError::NotFound.into())
}

/// The still comes with its answer. A voice message or video is announced
/// without bytes, and the socket reads its parts one by one.
pub(super) fn fetch(
    db: &Connection,
    sequence: i64,
    preview: bool,
    now: i64,
) -> DbResult<files::ResultFrame> {
    let Some(Media::Available {
        kind, name, size, ..
    }) = metadata(db, sequence, now)?
    else {
        return Err(GroupError::NotFound.into());
    };
    if !preview {
        return Ok((FileResponse::Media { kind, name, size }, vec![]));
    }
    let bytes = read_part(db, sequence, 0, now)?;
    let head = FileResponse::Media {
        kind,
        name: "still.jpg".into(),
        size: bytes.len() as u32,
    };
    Ok((head, bytes))
}

/// Inspect every voice message and video that can still be read, one part at
/// a time. What was on its way or going when the backup was made is nobody's
/// content, and the next start takes it away. Never put names in errors.
pub(in crate::groups) fn verify_media(db: &Connection) -> anyhow::Result<()> {
    if !db
        .prepare("SELECT 1 FROM sqlite_schema WHERE name='media'")?
        .exists([])?
    {
        return Ok(());
    }
    let mut posted = db.prepare(
        "SELECT m.id,m.kind,m.name,m.size,m.still,
         p.deleted OR c.kind<>'text' OR EXISTS(SELECT 1 FROM attachments a WHERE a.sequence=p.sequence)
         FROM media m JOIN channel_messages p USING(sequence) JOIN channels c ON c.id=p.channel
         WHERE m.size IS NOT NULL AND m.expires>0",
    )?;
    let mut parts =
        db.prepare("SELECT part,bytes FROM media_parts WHERE media=?1 ORDER BY part")?;
    let mut rows = posted.query([])?;
    while let Some(row) = rows.next()? {
        anyhow::ensure!(
            !row.get::<_, bool>(5)?,
            "media on a deleted or non-text post or beside an attachment"
        );
        let container = container(row.get_ref(2)?.as_str()?)
            .map_err(|_| anyhow::anyhow!("invalid media name"))?;
        anyhow::ensure!(
            kind(row.get_ref(1)?.as_str()?)? == MediaKind::Video || container == Container::WebM,
            "media type mismatch"
        );
        let still: usize = row.get(4)?;
        let mut cleaner = Cleaner::new(container, row.get(3)?);
        let mut bytes = parts.query([row.get::<_, i64>(0)?])?;
        for expected in i64::from(still == 0).. {
            let Some(part) = bytes.next()? else {
                break;
            };
            anyhow::ensure!(part.get::<_, i64>(0)? == expected, "missing media part");
            let bytes = part.get_ref(1)?.as_blob()?;
            let sound = if expected == 0 {
                bytes.len() == still && files::is_small(bytes, ImageFormat::Jpeg, STILL_SIDE)
            } else {
                cleaner.push(bytes, &mut vec![]).is_ok()
            };
            anyhow::ensure!(sound, "invalid media content");
        }
        cleaner
            .finish()
            .map_err(|_| anyhow::anyhow!("invalid media content"))?;
    }
    Ok(())
}
