//! File sockets carry one authorized operation. Never trace file names,
//! contents or signed frames. Dropping a transfer drops its socket.
use super::{PresenceConfig, Socket, authenticate_with_limits, group_creator_key};
use clarity_protocol::{Attachment, FileAction, FileKind, FileRequest, FileResponse, GroupError};
use futures_util::{SinkExt, StreamExt};
use tokio_tungstenite::tungstenite::{Message, protocol::WebSocketConfig};
use tracing::instrument::WithSubscriber;

pub const MAX_FILE_BYTES: usize = 4 * 1024 * 1024;
const CHUNK: usize = 4096;

pub struct FileClient {
    pub config: PresenceConfig,
    pub primary: Option<[u8; 32]>,
    pub group_id: String,
    pub channel_id: String,
}

async fn bounded<T>(op: impl Future<Output = Result<T, GroupError>>) -> Result<T, GroupError> {
    tokio::time::timeout(
        // The server ends a stalled transfer sooner, and any after 180 seconds.
        std::time::Duration::from_secs(190),
        Box::pin(op).with_subscriber(tracing::subscriber::NoSubscriber::default()),
    )
    .await
    .unwrap_or(Err(GroupError::Unavailable))
}

async fn response(socket: &mut Socket) -> Result<FileResponse, GroupError> {
    let Some(Ok(Message::Text(text))) = socket.next().await else {
        return Err(GroupError::Unavailable);
    };
    match serde_json::from_str(&text).map_err(|_| GroupError::Invalid)? {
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
            .ok_or(GroupError::Unavailable)?;
        let request = FileRequest {
            acting_for: self.primary.map(group_creator_key),
            group_id: self.group_id.clone(),
            channel_id: self.channel_id.clone(),
            action,
        };
        let text = serde_json::to_string(&request).map_err(|_| GroupError::Invalid)?;
        if text.len() > CHUNK {
            return Err(GroupError::Invalid);
        }
        socket
            .send(Message::text(text))
            .await
            .map_err(|_| GroupError::Unavailable)?;
        Ok(socket)
    }

    /// Reuse the original nonce and exact bytes only for explicit retries.
    pub async fn upload(&self, name: &str, bytes: &[u8], nonce: &str) -> Result<(), GroupError> {
        if !(1..=MAX_FILE_BYTES).contains(&bytes.len()) {
            return Err(GroupError::Invalid);
        }
        bounded(async {
            let mut socket = self
                .open(FileAction::Upload {
                    name: name.into(),
                    size: bytes.len() as u32,
                    nonce: nonce.into(),
                    body: "Shared a file".into(),
                })
                .await?;
            if !matches!(response(&mut socket).await?, FileResponse::Ready) {
                return Err(GroupError::Invalid);
            }
            for chunk in bytes.chunks(CHUNK) {
                socket
                    .send(Message::Binary(chunk.to_vec().into()))
                    .await
                    .map_err(|_| GroupError::Unavailable)?;
            }
            match response(&mut socket).await? {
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
    ) -> Result<Vec<u8>, GroupError> {
        bounded(async {
            let mut socket = self
                .open(FileAction::Fetch {
                    message_id: message_id.into(),
                    preview,
                })
                .await?;
            let size = checked_size(expected, preview, response(&mut socket).await?)?;
            let mut bytes = Vec::with_capacity(size);
            while bytes.len() < size {
                let Some(Ok(Message::Binary(chunk))) = socket.next().await else {
                    return Err(GroupError::Unavailable);
                };
                if chunk.len() != CHUNK.min(size - bytes.len()) {
                    return Err(GroupError::Invalid);
                }
                bytes.extend_from_slice(&chunk);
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
            && len <= 1024 * 1024
    } else {
        *kind == actual && *name == filename && *size == len
    };
    if !matches || !(1..=MAX_FILE_BYTES).contains(&(len as usize)) {
        return Err(GroupError::Invalid);
    }
    Ok(len as usize)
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
