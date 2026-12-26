//! File sockets carry one authorized operation. Never trace file names,
//! contents or signed frames. Dropping a transfer drops its socket.
use super::{PresenceConfig, Socket, authenticate_with_limits, group_creator_key};
use clarity_protocol::{
    Attachment, FileAction, FileKind, FileRequest, FileResponse, GroupError, Media, MediaKind,
    ReplyTarget,
};
use futures_util::{SinkExt, Stream, StreamExt};
use std::{sync::Arc, time::Duration};
use tokio_tungstenite::tungstenite::{self, Message, protocol::WebSocketConfig};
use tracing::instrument::WithSubscriber;

pub const MAX_FILE_BYTES: usize = 4 * 1024 * 1024;
/// No server takes a larger voice message or video. Its own limit is in the list of groups.
pub const MAX_MEDIA_BYTES: usize = 50 * 1024 * 1024;
/// The text of a file that was shared without one. The web app sends the same.
pub const FILE_CAPTION: &str = "Shared a file";
const CHUNK: usize = 4096;
/// The longest first frame the server takes. The longest text fits, however
/// much of it has to be escaped.
const LONGEST_REQUEST: usize = 8 * 1024;
const LARGEST_PREVIEW: u32 = 1024 * 1024;

/// Hears how many bytes have moved so far, with every chunk. It must not wait for anything.
pub type Moved<'a> = &'a (dyn Fn(usize) + Sync);

pub struct FileClient {
    pub config: PresenceConfig,
    pub primary: Option<[u8; 32]>,
    pub group_id: String,
    pub channel_id: String,
}

/// A voice message or a video with all that the server gets to know about it.
#[derive(Clone)]
pub struct MediaFile {
    pub kind: MediaKind,
    pub name: String,
    pub bytes: Arc<Vec<u8>>,
    pub milliseconds: u32,
    /// Width and height of a video.
    pub sides: Option<(u16, u16)>,
    /// How loud a voice message is over its length: up to 64 numbers from 0 to 31.
    pub waveform: Option<Vec<u8>>,
    /// A small picture of a video, a PNG or JPEG of at most 256 KB.
    pub still: Option<Arc<Vec<u8>>>,
}

/// The server ends a stalled transfer sooner, and any after 180 seconds and one more for every
/// 25,000 bytes.
async fn bounded<T>(
    size: usize,
    op: impl Future<Output = Result<T, GroupError>>,
) -> Result<T, GroupError> {
    tokio::time::timeout(
        Duration::from_secs(190 + size as u64 / 25_000),
        Box::pin(op).with_subscriber(tracing::subscriber::NoSubscriber::default()),
    )
    .await
    .unwrap_or(Err(GroupError::Unavailable))
}

type Frame = Result<Message, tungstenite::Error>;

async fn response(
    frames: &mut (impl Stream<Item = Frame> + Unpin),
) -> Result<FileResponse, GroupError> {
    let Some(Ok(Message::Text(text))) = frames.next().await else {
        return Err(GroupError::Unavailable);
    };
    said(&text)
}

fn said(text: &str) -> Result<FileResponse, GroupError> {
    match serde_json::from_str(text).map_err(|_| GroupError::Invalid)? {
        FileResponse::Error { error } => Err(error),
        other => Ok(other),
    }
}

impl FileClient {
    async fn open(&self, action: FileAction) -> Result<Socket, GroupError> {
        let mut config = self.config.clone();
        config.url.push_str("?transfer=1");
        let limits = WebSocketConfig::default()
            .max_frame_size(Some(CHUNK))
            .max_message_size(Some(CHUNK));
        let mut socket = Box::pin(authenticate_with_limits(config, Some(limits), false))
            .await
            .map_err(|_| GroupError::Unavailable)?;
        let request = FileRequest {
            acting_for: self.primary.map(group_creator_key),
            group_id: self.group_id.clone(),
            channel_id: self.channel_id.clone(),
            action,
        };
        let text = serde_json::to_string(&request).map_err(|_| GroupError::Invalid)?;
        if text.len() > LONGEST_REQUEST {
            return Err(GroupError::Invalid);
        }
        socket
            .send(Message::text(text))
            .await
            .map_err(|_| GroupError::Unavailable)?;
        Ok(socket)
    }

    /// `body` is the text of its message. Reuse the original nonce with the
    /// same text and exact bytes, and only for explicit retries.
    pub async fn upload(
        &self,
        name: &str,
        bytes: &[u8],
        body: &str,
        nonce: &str,
        moved: Moved<'_>,
    ) -> Result<(), GroupError> {
        if !(1..=MAX_FILE_BYTES).contains(&bytes.len()) {
            return Err(GroupError::Invalid);
        }
        let action = FileAction::Upload {
            name: name.into(),
            size: bytes.len() as u32,
            nonce: nonce.into(),
            body: body.into(),
        };
        self.give(action, &[bytes], nonce, moved).await
    }

    /// The same for a voice message or a video, which can also answer a message.
    pub async fn upload_media(
        &self,
        file: &MediaFile,
        body: &str,
        reply_to: Option<ReplyTarget>,
        nonce: &str,
        moved: Moved<'_>,
    ) -> Result<(), GroupError> {
        if !(1..=MAX_MEDIA_BYTES).contains(&file.bytes.len()) {
            return Err(GroupError::Invalid);
        }
        let still = file.still.as_ref().map_or(&[][..], |still| still);
        let action = FileAction::UploadMedia {
            nonce: nonce.into(),
            body: body.into(),
            reply_to,
            kind: file.kind,
            name: file.name.clone(),
            size: file.bytes.len() as u32,
            milliseconds: file.milliseconds,
            width: file.sides.map(|(width, _)| width),
            height: file.sides.map(|(_, height)| height),
            waveform: file.waveform.clone(),
            poster: still.len() as u32,
        };
        self.give(action, &[still, &file.bytes], nonce, moved).await
    }

    /// Sends the parts one after the other, each cut from its own start.
    async fn give(
        &self,
        action: FileAction,
        parts: &[&[u8]],
        nonce: &str,
        moved: Moved<'_>,
    ) -> Result<(), GroupError> {
        bounded(parts.iter().map(|part| part.len()).sum(), async {
            let mut socket = self.open(action).await?;
            if !matches!(response(&mut socket).await?, FileResponse::Ready) {
                return Err(GroupError::Invalid);
            }
            let (mut up, mut down) = socket.split();
            let send = async {
                let mut sent = 0;
                for chunk in parts.iter().flat_map(|part| part.chunks(CHUNK)) {
                    up.send(Message::Binary(chunk.to_vec().into())).await?;
                    sent += chunk.len();
                    moved(sent);
                }
                Ok::<_, tungstenite::Error>(())
            };
            let answer = response(&mut down);
            tokio::pin!(answer);
            // A refusal can come while the rest is still on its way, and it says why nothing more
            // can be sent.
            let answer = tokio::select! {
                biased;
                early = &mut answer => early,
                _ = send => answer.await,
            };
            match answer? {
                FileResponse::Stored { nonce: ack } if ack == nonce => Ok(()),
                _ => Err(GroupError::Invalid),
            }
        })
        .await
    }

    pub async fn fetch(
        &self,
        message_id: &str,
        expected: &Attachment,
        preview: bool,
        moved: Moved<'_>,
    ) -> Result<Vec<u8>, GroupError> {
        self.take(message_id, preview, MAX_FILE_BYTES, moved, |reply| {
            checked_size(expected, preview, reply)
        })
        .await
    }

    /// The same for a voice message or a video. Its preview is the still, a JPEG.
    pub async fn fetch_media(
        &self,
        message_id: &str,
        expected: &Media,
        preview: bool,
        moved: Moved<'_>,
    ) -> Result<Vec<u8>, GroupError> {
        let size = match expected {
            Media::Available { size, .. } if !preview => *size,
            _ => LARGEST_PREVIEW,
        };
        self.take(message_id, preview, size as usize, moved, |reply| {
            checked_media(expected, preview, reply)
        })
        .await
    }

    async fn take(
        &self,
        message_id: &str,
        preview: bool,
        about: usize,
        moved: Moved<'_>,
        checked: impl FnOnce(FileResponse) -> Result<usize, GroupError>,
    ) -> Result<Vec<u8>, GroupError> {
        bounded(about, async {
            let mut socket = self
                .open(FileAction::Fetch {
                    message_id: message_id.into(),
                    preview,
                })
                .await?;
            let size = checked(response(&mut socket).await?)?;
            let mut bytes = Vec::with_capacity(size);
            while bytes.len() < size {
                let chunk = match socket.next().await {
                    Some(Ok(Message::Binary(chunk))) => chunk,
                    // Access can end on the way.
                    Some(Ok(Message::Text(text))) => {
                        return Err(said(&text).err().unwrap_or(GroupError::Invalid));
                    }
                    _ => return Err(GroupError::Unavailable),
                };
                if chunk.len() != CHUNK.min(size - bytes.len()) {
                    return Err(GroupError::Invalid);
                }
                bytes.extend_from_slice(&chunk);
                moved(bytes.len());
            }
            Ok(bytes)
        })
        .await
    }
}

fn checked_size(
    expected: &Attachment,
    preview: bool,
    reply: FileResponse,
) -> Result<usize, GroupError> {
    let Attachment::Available {
        kind, name, size, ..
    } = expected
    else {
        return Err(GroupError::NotFound);
    };
    let FileResponse::Content {
        kind: actual,
        name: filename,
        size: len,
    } = reply
    else {
        return Err(GroupError::Invalid);
    };
    let matches = if preview {
        *kind != FileKind::Text
            && actual == FileKind::Png
            && filename == "preview.png"
            && len <= LARGEST_PREVIEW
    } else {
        *kind == actual && *name == filename && *size == len
    };
    within(matches, len, MAX_FILE_BYTES)
}

fn checked_media(
    expected: &Media,
    preview: bool,
    reply: FileResponse,
) -> Result<usize, GroupError> {
    let Media::Available {
        kind,
        name,
        size,
        poster,
        ..
    } = expected
    else {
        return Err(GroupError::NotFound);
    };
    let FileResponse::Media {
        kind: actual,
        name: filename,
        size: len,
    } = reply
    else {
        return Err(GroupError::Invalid);
    };
    let matches = *kind == actual
        && if preview {
            *poster && filename == "still.jpg" && len <= LARGEST_PREVIEW
        } else {
            *name == filename && *size == len
        };
    within(matches, len, MAX_MEDIA_BYTES)
}

fn within(matches: bool, len: u32, most: usize) -> Result<usize, GroupError> {
    let len = len as usize;
    match matches && (1..=most).contains(&len) {
        true => Ok(len),
        false => Err(GroupError::Invalid),
    }
}

#[test]
fn download_requires_confirmed_metadata_and_a_bounded_png_preview() {
    let file = Attachment::Available {
        kind: FileKind::Jpeg,
        name: "photo.jpg".into(),
        size: 4097,
        expires_at: 50,
    };
    let content = |name: &str, kind, size| FileResponse::Content {
        name: name.into(),
        kind,
        size,
    };
    let full = || content("photo.jpg", FileKind::Jpeg, 4097);
    assert_eq!(checked_size(&file, false, full()), Ok(4097));
    assert!(checked_size(&Attachment::Expired, false, full()).is_err());
    assert!(checked_size(&file, true, full()).is_err());
    assert!(checked_size(&file, false, content("other.jpg", FileKind::Jpeg, 4097)).is_err());
    assert!(checked_size(&file, false, content("photo.jpg", FileKind::Jpeg, 1)).is_err());
    for n in [0, 1024 * 1024 + 1] {
        assert!(checked_size(&file, true, content("preview.png", FileKind::Png, n)).is_err());
    }
    assert_eq!(
        checked_size(&file, true, content("preview.png", FileKind::Png, 128)),
        Ok(128)
    );
}

#[test]
fn a_video_is_only_taken_for_what_its_message_says() {
    let media = |kind, size, poster| Media::Available {
        kind,
        name: "a.webm".into(),
        size,
        milliseconds: 1,
        width: None,
        height: None,
        waveform: None,
        poster,
        expires_at: 50,
    };
    let answer = |kind, name: &str, size| FileResponse::Media {
        kind,
        name: name.into(),
        size,
    };
    let (voice, video) = (MediaKind::Voice, MediaKind::Video);
    let film = media(video, 5000, true);
    let whole = |kind, name, size| checked_media(&film, false, answer(kind, name, size));
    assert_eq!(whole(video, "a.webm", 5000), Ok(5000));
    assert!(whole(voice, "a.webm", 5000).is_err());
    assert!(whole(video, "b.webm", 5000).is_err());
    assert!(whole(video, "a.webm", 4999).is_err());
    let still = |size| answer(video, "still.jpg", size);
    assert_eq!(checked_media(&film, true, still(9)), Ok(9));
    assert!(checked_media(&film, true, still(LARGEST_PREVIEW + 1)).is_err());
    assert!(checked_media(&film, true, answer(video, "a.webm", 9)).is_err());
    let without = media(video, 5000, false);
    assert!(checked_media(&without, true, still(9)).is_err());
    assert_eq!(
        checked_media(&Media::Expired, false, still(9)),
        Err(GroupError::NotFound)
    );
    let most = MAX_MEDIA_BYTES as u32;
    for (size, taken) in [(most, true), (most + 1, false)] {
        let huge = media(voice, size, false);
        let sent = answer(voice, "a.webm", size);
        assert_eq!(checked_media(&huge, false, sent).is_ok(), taken);
    }
}
