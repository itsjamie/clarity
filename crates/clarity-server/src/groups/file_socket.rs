//! One operation per independently authenticated group socket. No file
//! paths, storage keys or download credentials cross the wire.
use super::{
    AppState, Groups, Job, send,
    store::files::{ResultFrame, Transfer, Upload},
};
use axum::extract::ws::{Message, WebSocket};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use clarity_protocol::{FileAction, FileRequest, FileResponse, GroupError};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::sync::{OwnedSemaphorePermit, oneshot};

/// Leaves a 4 MiB file enough time at 200 kbit/s. Clients wait a little longer.
const DEADLINE: Duration = Duration::from_secs(180);
/// The longest wait for one frame to arrive or leave.
const STALL: Duration = Duration::from_secs(15);
/// Below the server-wide limit, so one account cannot occupy every slot.
const PER_ACCOUNT: usize = 2;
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

/// Running transfers by authorized account. Linked devices share a count.
#[derive(Clone, Default)]
pub(super) struct Accounts(Arc<Mutex<HashMap<String, usize>>>);

struct Lease(Accounts, String);

impl Accounts {
    fn enter(&self, account: String) -> Option<Lease> {
        let mut running = self.0.lock().expect("file transfers");
        let count = running.entry(account.clone()).or_default();
        if *count >= PER_ACCOUNT {
            return None;
        }
        *count += 1;
        Some(Lease(self.clone(), account))
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        let mut running = self.0.0.lock().expect("file transfers");
        if let Some(count) = running.get_mut(&self.1) {
            *count -= 1;
            if *count == 0 {
                running.remove(&self.1);
            }
        }
    }
}

type Permit = (OwnedSemaphorePermit, Lease);

async fn submit(groups: &Groups, job: Transfer) -> Result<ResultFrame, GroupError> {
    let (response, result) = oneshot::channel();
    groups
        .submit(
            Job::Transfer {
                job: Box::new(job),
                response,
            },
            result,
        )
        .await
}

async fn exchange(
    socket: &mut WebSocket,
    groups: &Groups,
    key: [u8; 32],
) -> Result<(ResultFrame, Permit), GroupError> {
    let Ok(Some(Ok(Message::Text(text)))) = tokio::time::timeout(STALL, socket.recv()).await else {
        return Err(GroupError::Invalid);
    };
    let request: FileRequest = serde_json::from_str(&text).map_err(|_| GroupError::Invalid)?;
    let permit = groups.transfers.clone().try_acquire_owned().map_err(|_| {
        groups.counters.transfers_full.fetch_add(1, super::Relaxed);
        GroupError::LimitReached
    })?;
    let result = submit(
        groups,
        Transfer {
            key,
            request: request.clone(),
            upload: None,
        },
    )
    .await?;
    // Count the account only once it is authorized, so nobody can use up
    // someone else's share by naming their account.
    let account = request
        .acting_for
        .clone()
        .unwrap_or_else(|| STANDARD.encode(key));
    let lease = groups
        .transferring
        .enter(account)
        .ok_or(GroupError::LimitReached)?;
    let permit = (permit, lease);
    let FileAction::Upload { name, size, .. } = &request.action else {
        return Ok((result, permit));
    };
    if !matches!(result.0, FileResponse::Ready) {
        return Err(GroupError::Unavailable);
    }
    send(socket, FileResponse::Ready, STALL)
        .await
        .ok_or(GroupError::Unavailable)?;
    let mut bytes = Vec::with_capacity(*size as usize);
    let mut progress = Progress::Receiving(*size as usize);
    while progress != Progress::Complete {
        let chunk = tokio::time::timeout(STALL, socket.recv())
            .await
            .map_err(|_| GroupError::Unavailable)?;
        let Some(Ok(Message::Binary(chunk))) = chunk else {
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
            Err(error) => return send(&mut socket, FileResponse::Error { error }, STALL).await,
        };
        send(&mut socket, reply, STALL).await?;
        for chunk in bytes.chunks(CHUNK) {
            tokio::time::timeout(STALL, socket.send(Message::Binary(chunk.to_vec().into())))
                .await
                .ok()?
                .ok()?;
        }
        Some(())
    })
    .await
    .ok()?
}

#[test]
fn one_account_cannot_occupy_every_transfer_slot() {
    const { assert!(PER_ACCOUNT < super::TRANSFERS) };
    let accounts = Accounts::default();
    let first = accounts.enter("a".into()).unwrap();
    let _second = accounts.enter("a".into()).unwrap();
    assert!(accounts.enter("a".into()).is_none());
    let other = accounts.enter("b".into()).unwrap();
    drop(first);
    drop(other);
    assert!(accounts.enter("a".into()).is_some());
    assert!(!accounts.0.lock().unwrap().contains_key("b"));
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
