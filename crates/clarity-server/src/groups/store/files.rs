//! File bodies are never part of chat history or a public resource.
//! Upload validation runs off the SQLite worker. A fresh transaction
//! rechecks the signer and membership before committing or returning bytes.
use super::{DbResult, Store, Update, direct, media, messages, principal};
use crate::groups::metadata;
use clarity_protocol::{
    Attachment, FileAction, FileKind, FileRequest, FileResponse, GroupCommand, GroupError, code,
};
use image::{
    DynamicImage, ImageDecoder, ImageFormat, ImageReader, Limits, imageops::FilterType,
    metadata::Orientation,
};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use std::io::Cursor;

pub(in crate::groups) const MAX_FILE: usize = 4 * 1024 * 1024;
const ACCOUNT_LIMIT: i64 = 32 * 1024 * 1024;
const TOTAL_LIMIT: i64 = 256 * 1024 * 1024;
pub(super) const TTL: i64 = 7 * 24 * 3600;
// Enough to parse any metadata an accepted file can hold uncompressed.
const METADATA_LIMIT: u64 = 4 * MAX_FILE as u64;
const PIXEL_LIMIT: u64 = 96 * 1024 * 1024;
const PREVIEW_SIDE: u32 = 384;
// Room for the usual 12 MP camera sizes, such as 4032 by 3024.
const MAX_PIXELS: u64 = 12_500_000;

pub(in crate::groups) struct Upload {
    name: String,
    kind: &'static str,
    /// The size as it was sent. A picture is smaller without its metadata.
    sent: usize,
    payload: Vec<u8>,
    pub(super) preview: Option<Vec<u8>>,
}

/// The ending of a name in small letters, once the name is fit for any disk.
pub(super) fn ending(name: &str) -> Result<String, GroupError> {
    let (stem, extension) = name.rsplit_once('.').ok_or(GroupError::Invalid)?;
    let upper = stem.to_ascii_uppercase();
    let device = matches!(upper.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || ["COM", "LPT"].iter().any(|prefix| {
            upper.strip_prefix(prefix).is_some_and(|suffix| {
                suffix.chars().count() == 1 && suffix.chars().all(char::is_numeric)
            })
        });
    if device
        || name.len() > 120
        || stem.trim().is_empty()
        || stem.trim() != stem
        || !stem
            .chars()
            .all(|c| c.is_alphanumeric() || " _-()".contains(c))
    {
        return Err(GroupError::Invalid);
    }
    Ok(extension.to_ascii_lowercase())
}

fn format(name: &str) -> Result<&'static str, GroupError> {
    match ending(name)?.as_str() {
        "png" => Ok("png"),
        "jpg" | "jpeg" => Ok("jpeg"),
        "txt" => Ok("text"),
        _ => Err(GroupError::Invalid),
    }
}

fn kind(value: &str) -> rusqlite::Result<FileKind> {
    match value {
        "png" => Ok(FileKind::Png),
        "jpeg" => Ok(FileKind::Jpeg),
        "text" => Ok(FileKind::Text),
        _ => Err(rusqlite::Error::InvalidQuery),
    }
}

/// Opening a PNG inflates its color profile before any pixel is read, and
/// the decoder keeps the limit it was opened with. A profile over the limit
/// is skipped, so a small file cannot expand into a large allocation.
pub(super) fn open_image(
    payload: &[u8],
    format: ImageFormat,
) -> image::ImageResult<impl ImageDecoder + '_> {
    let mut limits = Limits::default();
    limits.max_alloc = Some(METADATA_LIMIT);
    let mut source = ImageReader::with_format(Cursor::new(payload), format);
    source.limits(limits);
    source.into_decoder()
}

/// Decodes a picture within these bounds, upright and no longer than `side`.
pub(super) fn shrink(
    payload: &[u8],
    format: ImageFormat,
    pixels: u64,
    side: u32,
) -> Option<DynamicImage> {
    let mut source = open_image(payload, format).ok()?;
    let (w, h) = source.dimensions();
    if w == 0 || h == 0 || w > 8192 || h > 8192 || u64::from(w) * u64::from(h) > pixels {
        return None;
    }
    let mut limits = Limits::default();
    limits.max_image_width = Some(w);
    limits.max_image_height = Some(h);
    limits.max_alloc = Some(PIXEL_LIMIT);
    limits.reserve(source.total_bytes()).ok()?;
    source.set_limits(limits).ok()?;
    // The small picture has no metadata, so turn its pixels upright.
    let orientation = source.orientation().unwrap_or(Orientation::NoTransforms);
    let decoded = DynamicImage::from_decoder(source).ok()?;
    // The fast way takes whole pixels and leaves jagged edges near the size of the original. So it
    // only makes large pictures smaller, and the rest of the way is even.
    let near = decoded.thumbnail(w.min(2 * side), h.min(2 * side));
    let mut small = near.resize(w.min(side), h.min(side), FilterType::Triangle);
    small.apply_orientation(orientation);
    Some(small)
}

/// Pictures lose what tells where and with what they were made.
fn clean(kind: &str, sent: Vec<u8>) -> Option<Vec<u8>> {
    match kind {
        "png" => metadata::png(&sent),
        "jpeg" => metadata::jpeg(&sent),
        _ => Some(sent),
    }
}

impl Upload {
    pub(in crate::groups) fn validate(name: String, payload: Vec<u8>) -> Result<Self, GroupError> {
        let bad = GroupError::Invalid;
        let sent = payload.len();
        if !(1..=MAX_FILE).contains(&sent) {
            return Err(bad);
        }
        let kind = format(&name)?;
        let payload = clean(kind, payload).ok_or(bad)?;
        let preview = if kind == "text" {
            let text = std::str::from_utf8(&payload).map_err(|_| bad)?;
            if text
                .chars()
                .any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t'))
            {
                return Err(bad);
            }
            None
        } else {
            let format = if kind == "png" {
                ImageFormat::Png
            } else {
                ImageFormat::Jpeg
            };
            let small = shrink(&payload, format, MAX_PIXELS, PREVIEW_SIDE).ok_or(bad)?;
            let mut output = Cursor::new(Vec::new());
            small
                .to_rgba8()
                .write_to(&mut output, ImageFormat::Png)
                .map_err(|_| bad)?;
            Some(output.into_inner())
        };
        Ok(Self {
            name,
            kind,
            sent,
            payload,
            preview,
        })
    }
}

/// Any small picture passes. Another version of the image library can encode
/// the same photo differently, and that must not reject a sound backup.
pub(super) fn is_small(picture: &[u8], format: ImageFormat, side: u32) -> bool {
    open_image(picture, format).is_ok_and(|source| {
        let (w, h) = source.dimensions();
        (1..=side).contains(&w)
            && (1..=side).contains(&h)
            && DynamicImage::from_decoder(source).is_ok()
    })
}

/// Inspect one retained file at a time, including unpruned expired bytes.
/// Expiry markers have no bytes. Never put filenames or contents in errors.
pub(in crate::groups) fn verify_attachments(db: &Connection) -> anyhow::Result<()> {
    let mut query = db.prepare(
        "SELECT a.name,a.kind,a.payload,a.preview,m.deleted,c.kind
         FROM attachments a JOIN channel_messages m USING(sequence)
         JOIN channels c ON c.id=m.channel",
    )?;
    let mut rows = query.query([])?;
    while let Some(row) = rows.next()? {
        anyhow::ensure!(
            !row.get::<_, bool>(4)? && row.get_ref(5)?.as_str()? == "text",
            "attachment on deleted or non-text post"
        );
        let Some(payload) = row.get_ref(2)?.as_blob_or_null()? else {
            continue;
        };
        let name = row.get_ref(0)?.as_str()?;
        anyhow::ensure!(name.len() <= 120, "invalid attachment name");
        let checked = Upload::validate(name.to_owned(), payload.to_vec())
            .map_err(|_| anyhow::anyhow!("invalid attachment content or name"))?;
        anyhow::ensure!(
            checked.kind == row.get_ref(1)?.as_str()?,
            "attachment type mismatch"
        );
        anyhow::ensure!(
            match row.get_ref(3)?.as_blob_or_null()? {
                Some(preview) => {
                    checked.preview.is_some() && is_small(preview, ImageFormat::Png, PREVIEW_SIDE)
                }
                None => checked.preview.is_none(),
            },
            "attachment preview mismatch"
        );
    }
    Ok(())
}

pub(super) fn metadata(
    db: &Connection,
    sequence: i64,
    now: i64,
) -> rusqlite::Result<Option<Attachment>> {
    db.prepare_cached(
        "SELECT expires,name,kind,length(payload) FROM attachments WHERE sequence=?1",
    )?
    .query_row([sequence], |r| {
        let expires: i64 = r.get(0)?;
        if expires <= now || matches!(r.get_ref(1)?, rusqlite::types::ValueRef::Null) {
            return Ok(Attachment::Expired);
        }
        Ok(Attachment::Available {
            kind: kind(&r.get::<_, String>(2)?)?,
            name: r.get(1)?,
            size: r.get(3)?,
            expires_at: r.get(0)?,
        })
    })
    .optional()
}

impl Store {
    pub(in crate::groups) fn expire_files(&self, now: i64) -> rusqlite::Result<usize> {
        let db = &self.0;
        db.execute("UPDATE attachments SET payload=NULL,preview=NULL,name=NULL,kind=NULL WHERE expires<=?1 AND payload IS NOT NULL",[now])
    }
}

pub(super) fn attach(
    db: &Connection,
    sequence: i64,
    actor: &str,
    now: i64,
    f: &Upload,
    inserted: bool,
) -> DbResult<()> {
    if !inserted {
        let stored: Option<Vec<u8>> = db
            .query_row(
                "SELECT payload FROM attachments
                 WHERE sequence=?1 AND name=?2 AND expires>?3 AND payload IS NOT NULL",
                params![sequence, f.name, now],
                |r| r.get(0),
            )
            .optional()?;
        // An earlier version stored pictures as they were sent.
        let same = stored
            .and_then(|stored| clean(f.kind, stored))
            .is_some_and(|stored| stored == f.payload);
        return if same {
            Ok(())
        } else {
            Err(GroupError::Conflict.into())
        };
    }
    let extra = (f.payload.len() + f.preview.as_ref().map_or(0, Vec::len)) as i64;
    let (total, personal, count, owned): (i64, i64, i64, i64) = db.query_row(
        "SELECT coalesce(sum(bytes),0),coalesce(sum(bytes) FILTER (WHERE author=?1),0),
         count(*),count(*) FILTER (WHERE author=?1)
         FROM (SELECT m.author,length(a.payload)+coalesce(length(a.preview),0) AS bytes
           FROM attachments a JOIN channel_messages m USING(sequence) WHERE a.payload IS NOT NULL)",
        [actor],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
    )?;
    if count >= 4096
        || owned >= 512
        || total + extra > TOTAL_LIMIT
        || personal + extra > ACCOUNT_LIMIT
    {
        return Err(GroupError::LimitReached.into());
    }
    db.execute("INSERT INTO attachments(sequence,expires,name,kind,payload,preview) VALUES(?1,?2,?3,?4,?5,?6)",
        params![sequence,now+TTL,f.name,f.kind,f.payload,f.preview])?;
    Ok(())
}

pub(in crate::groups) struct Transfer {
    pub(in crate::groups) key: [u8; 32],
    pub(in crate::groups) request: FileRequest,
    pub(in crate::groups) upload: Option<Upload>,
}

pub(in crate::groups) type ResultFrame = (FileResponse, Vec<u8>);
type Transferred = (FileResponse, Vec<u8>, Option<Update>);

/// The account that a request acts for and the code of the key that signed,
/// once both may do this in the conversation.
pub(super) fn authorize(
    db: &Connection,
    key: &[u8; 32],
    request: &FileRequest,
) -> DbResult<(String, String)> {
    let signer = code::encode(key);
    let scope = GroupCommand::History {
        group_id: request.group_id.clone(),
        channel_id: request.channel_id.clone(),
        before: None,
    };
    let actor = principal(db, &signer, key, request.acting_for.as_deref(), &scope)?;
    let access = match request.action {
        FileAction::Upload { .. } | FileAction::UploadMedia { .. } => direct::Access::Write,
        FileAction::Fetch { .. } => direct::Access::Read,
    };
    let (group, channel) = (&request.group_id, &request.channel_id);
    messages::authorize(db, group, channel, &actor, &signer, access)?;
    Ok((actor, signer))
}

impl Store {
    pub(in crate::groups) fn transfer(
        &mut self,
        job: Transfer,
        now: i64,
    ) -> Result<Transferred, GroupError> {
        self.transfer_inner(job, now).map_err(|err| err.0)
    }

    fn transfer_inner(&mut self, job: Transfer, now: i64) -> DbResult<Transferred> {
        let Transfer {
            key,
            request,
            upload,
        } = job;
        let tx = self
            .0
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let (actor, signer) = authorize(&tx, &key, &request)?;
        let FileRequest {
            acting_for: _,
            group_id,
            channel_id,
            action,
        } = request;
        let result = match action {
            FileAction::Upload {
                name,
                size,
                nonce,
                body,
            } => {
                format(&name)?;
                messages::validate_body(&body)?;
                messages::validate_nonce(&nonce)?;
                if !(1..=MAX_FILE).contains(&(size as usize)) {
                    return Err(GroupError::Invalid.into());
                }
                let Some(file) = upload else {
                    return Ok((FileResponse::Ready, vec![], None));
                };
                // Completing an Exif can add a few bytes.
                let fits = file.payload.len() <= MAX_FILE;
                if file.name != name || file.sent != size as usize || !fits {
                    return Err(GroupError::Invalid.into());
                }
                let command = GroupCommand::PostMessage {
                    group_id,
                    channel_id,
                    nonce: nonce.clone(),
                    body,
                    reply_to: None,
                };
                let carried = messages::Carried::File(&file);
                let (_, update) =
                    messages::execute(&tx, &actor, &signer, command, now, self.1, carried)?;
                (FileResponse::Stored { nonce }, vec![], update)
            }
            FileAction::Fetch {
                message_id,
                preview,
            } => {
                let sequence = messages::cursor(&tx, &channel_id, &message_id, &actor, &signer)?;
                let file: Option<(String, FileKind, Vec<u8>)> = tx
                    .query_row(
                        "SELECT name,kind,CASE WHEN ?3 THEN preview ELSE payload END
                       FROM attachments WHERE sequence=?1 AND expires>?2 AND payload IS NOT NULL
                       AND (NOT ?3 OR preview IS NOT NULL)",
                        params![sequence, now, preview],
                        |r| Ok((r.get(0)?, kind(&r.get::<_, String>(1)?)?, r.get(2)?)),
                    )
                    .optional()?;
                let Some((name, kind, data)) = file else {
                    let (head, bytes) = media::fetch(&tx, sequence, preview, now)?;
                    return Ok((head, bytes, None));
                };
                let (name, kind) = if preview {
                    ("preview.png".to_owned(), FileKind::Png)
                } else {
                    (name, kind)
                };
                (
                    FileResponse::Content {
                        name,
                        kind,
                        size: data.len() as u32,
                    },
                    data,
                    None,
                )
            }
            // Larger than one job should be. It has steps of its own.
            FileAction::UploadMedia { .. } => return Err(GroupError::Invalid.into()),
        };
        tx.commit()?;
        Ok(result)
    }
}
