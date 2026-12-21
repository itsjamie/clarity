//! One operation per independently authenticated group socket. No file
//! paths, storage keys or download credentials cross the wire.
use super::{
    AppState, Groups, Job, send,
    store::files::{ResultFrame, Transfer, Upload},
};
use axum::extract::ws::{Message, WebSocket};
use clarity_protocol::{FileAction, FileRequest, FileResponse, GroupError};
use std::time::Duration;
use tokio::sync::oneshot;

const DEADLINE: Duration = Duration::from_secs(60);
const CHUNK: usize = 4096;

/// Receiving expects one full binary chunk or the exact final remainder.
/// Each chunk reduces the remaining count. Complete and Invalid are terminal.
/// A socket owns exactly one instance, discarded on timeout or disconnect.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Progress {
    Receiving(usize),
    Complete,
    Invalid,
}

impl Progress {
    fn accept(self, len: usize) -> Self {
        match self {
            Self::Receiving(left) if len > 0 && len == left.min(CHUNK) => {
                if left == len {
                    Self::Complete
                } else {
                    Self::Receiving(left - len)
                }
            }
            Self::Receiving(_) => Self::Invalid,
            terminal => terminal,
        }
    }
}

async fn submit(groups: &Groups, job: Transfer) -> Result<ResultFrame, GroupError> {
    let (response, result) = oneshot::channel();
    groups
        .queue
        .try_send(Job::Transfer {
            job: Box::new(job),
            response,
        })
        .map_err(|_| GroupError::Unavailable)?;
    result.await.unwrap_or(Err(GroupError::Unavailable))
}

async fn exchange(
    socket: &mut WebSocket,
    groups: &Groups,
    key: [u8; 32],
) -> Result<(ResultFrame, tokio::sync::OwnedSemaphorePermit), GroupError> {
    let Some(Ok(Message::Text(text))) = socket.recv().await else {
        return Err(GroupError::Invalid);
    };
    let request: FileRequest = serde_json::from_str(&text).map_err(|_| GroupError::Invalid)?;
    let permit = groups
        .transfers
        .clone()
        .try_acquire_owned()
        .map_err(|_| GroupError::LimitReached)?;
    let result = submit(
        groups,
        Transfer {
            key,
            request: request.clone(),
            upload: None,
        },
    )
    .await?;
    let FileAction::Upload { name, size, .. } = &request.action else {
        return Ok((result, permit));
    };
    if !matches!(result.0, FileResponse::Ready) {
        return Err(GroupError::Unavailable);
    }
    send(socket, FileResponse::Ready, DEADLINE)
        .await
        .ok_or(GroupError::Unavailable)?;
    let mut bytes = Vec::with_capacity(*size as usize);
    let mut progress = Progress::Receiving(*size as usize);
    while progress != Progress::Complete {
        let Some(Ok(Message::Binary(chunk))) = socket.recv().await else {
            return Err(GroupError::Invalid);
        };
        progress = progress.accept(chunk.len());
        if progress == Progress::Invalid {
            return Err(GroupError::Invalid);
        }
        bytes.extend_from_slice(&chunk);
    }
    let name = name.clone();
    // Retain the permit even if a timeout abandons the blocking decoder.
    let (upload, _permit) =
        tokio::task::spawn_blocking(move || (Upload::validate(name, bytes), permit))
            .await
            .map_err(|_| GroupError::Unavailable)?;
    submit(
        groups,
        Transfer {
            key,
            request,
            upload: Some(upload?),
        },
    )
    .await
    .map(|frame| (frame, _permit))
}

pub(super) async fn serve(
    mut socket: WebSocket,
    groups: &Groups,
    state: &AppState,
    ip: &str,
    key: [u8; 32],
) -> Option<()> {
    tokio::time::timeout(DEADLINE, async {
        let result = if state.rate_limits.check("group-files", ip, 24) {
            exchange(&mut socket, groups, key).await
        } else {
            Err(GroupError::RateLimited)
        };
        let ((reply, bytes), _permit) = match result {
            Ok(success) => success,
            Err(error) => return send(&mut socket, FileResponse::Error { error }, DEADLINE).await,
        };
        send(&mut socket, reply, DEADLINE).await?;
        for chunk in bytes.chunks(CHUNK) {
            socket
                .send(Message::Binary(chunk.to_vec().into()))
                .await
                .ok()?;
        }
        Some(())
    })
    .await
    .ok()?
}

#[test]
fn only_exact_ordered_chunk_lengths_complete_one_transfer() {
    use Progress::*;
    assert_eq!(Receiving(4097).accept(4096), Receiving(1));
    assert_eq!(Receiving(1).accept(1), Complete);
    assert_eq!(Receiving(4096).accept(4096), Complete);
    assert_eq!(Receiving(2).accept(0), Invalid);
    assert_eq!(Receiving(2).accept(3), Invalid);
    assert_eq!(Receiving(4097).accept(4095), Invalid);
    assert_eq!(Complete.accept(1), Complete);
    assert_eq!(Invalid.accept(1), Invalid);
}
