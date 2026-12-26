//! Voice messages and videos on the wire. The socket takes or sends the next
//! part only when the database is done with the one before. So a transfer holds
//! a part or two in memory, never the file, and a chat message waits for one
//! part of each transfer at most.
use super::{
    Groups, Job, Relaxed,
    activity::Update,
    file_socket::{Accounts, CHUNK, Lease, Progress, STALL, account, next_chunk, send_chunks},
    metadata::Cleaner,
    send,
    store::{
        Store,
        media::{self, Arrived, MAX_MEDIA, PART, Signed, time_for},
    },
};
use anyhow::Context;
use axum::{body::Bytes, extract::ws::WebSocket};
use clarity_protocol::{FileAction, FileResponse, GroupError, MediaLimits};
use sha2::{Digest, Sha256};
#[cfg(test)]
use std::time::Duration;
use std::{
    ffi::OsString,
    sync::{Arc, atomic::AtomicU64},
};
use tokio::{
    runtime::Handle,
    sync::{OwnedSemaphorePermit, Semaphore, mpsc, oneshot},
    time::{Instant, timeout, timeout_at},
};

const SLOTS: usize = 4;
// Every chunk but the last of a file is full.
const _: () = assert!(PART.is_multiple_of(CHUNK));

/// What the transfers of voice messages and videos share. They have slots of
/// their own, so that pictures and text files never wait for them.
#[derive(Clone)]
pub(super) struct Transfers {
    slots: Arc<Semaphore>,
    accounts: Accounts,
    busy: Arc<AtomicU64>,
    /// Bytes for all of them in the database. Zero takes none.
    total: u64,
}

/// `GROUPS_MEDIA_MB` in bytes. Compose files pass an unset variable as an
/// empty one.
pub(super) fn total(value: Option<OsString>) -> anyhow::Result<u64> {
    let megabytes = match value.filter(|value| !value.is_empty()) {
        None => 1024,
        Some(value) => value
            .to_str()
            .and_then(|value| value.parse().ok())
            .filter(|megabytes| *megabytes <= 16384)
            .context("GROUPS_MEDIA_MB must be between 0 and 16384")?,
    };
    Ok(megabytes * 1024 * 1024)
}

impl Transfers {
    pub(super) fn new(total: u64) -> Self {
        Self {
            slots: Arc::new(Semaphore::new(SLOTS)),
            accounts: Accounts::default(),
            busy: Arc::default(),
            total,
        }
    }

    /// Leaves room for a still, so that one of this size always fits at first.
    pub(super) fn limits(&self) -> Option<MediaLimits> {
        let most = self.total.saturating_sub(PART as u64);
        let size = most.min(MAX_MEDIA.into()) as u32;
        (size > 0).then_some(MediaLimits { size })
    }

    pub(super) fn running(&self) -> u64 {
        (SLOTS - self.slots.available_permits()) as u64
    }

    pub(super) fn busy(&self) -> u64 {
        self.busy.load(Relaxed)
    }

    fn slot(&self) -> Result<OwnedSemaphorePermit, GroupError> {
        self.slots.clone().try_acquire_owned().map_err(|_| {
            self.busy.fetch_add(1, Relaxed);
            GroupError::Busy
        })
    }

    fn lease(&self, signed: &Signed) -> Result<Lease, GroupError> {
        self.accounts
            .enter(account(&signed.key, &signed.request))
            .ok_or(GroupError::Busy)
    }
}

/// The time of one transfer. A slot is there for everybody, so nobody keeps one
/// with a trickle of bytes: at any moment, what has passed may have taken three
/// minutes and what 25 KB a second need for it. Every part checks the access of
/// its sender again. When parts come slowly, the time does.
struct Pace {
    begun: Instant,
    bytes: u32,
    checked: Instant,
}

impl Pace {
    fn new(now: Instant) -> Self {
        Self {
            begun: now,
            bytes: 0,
            checked: now,
        }
    }

    /// Counts the next bytes, and says when they have to have passed.
    fn limit(&mut self, bytes: usize) -> Instant {
        self.bytes += bytes as u32;
        self.begun + time_for(self.bytes)
    }

    /// Whether it is time to check the access of a slow sender.
    fn check(&mut self, now: Instant) -> bool {
        let due = now - self.checked >= STALL;
        if due {
            self.checked = now;
        }
        due
    }
}

/// Runs on the thread that owns the database, with the time there. Says what it
/// changed on the pages of others.
pub(super) type Step = Box<dyn FnOnce(&mut Store, i64) -> Option<Update> + Send>;

impl Groups {
    /// One step of a transfer. It waits when the queue is full, because one
    /// busy moment should not cost somebody a whole video.
    async fn step<T: Send + 'static>(
        &self,
        work: impl FnOnce(&mut Store, i64) -> Result<T, GroupError> + Send + 'static,
    ) -> Result<T, GroupError> {
        self.change(move |store, now| Ok((work(store, now)?, None)))
            .await
    }

    /// The same for a step that others may have to hear of.
    async fn change<T: Send + 'static>(
        &self,
        work: impl FnOnce(&mut Store, i64) -> Result<(T, Option<Update>), GroupError> + Send + 'static,
    ) -> Result<T, GroupError> {
        let (answer, result) = oneshot::channel();
        let step = Box::new(move |store: &mut Store, now| {
            // The transfer may have ended while this waited.
            if answer.is_closed() {
                return None;
            }
            let (found, update) = work(store, now).map_or_else(
                |error| (Err(error), None),
                |(found, update)| (Ok(found), update),
            );
            let _ = answer.send(found);
            update
        });
        let _ = self.queue.send(Job::Media(step)).await;
        let result = result.await.unwrap_or(Err(GroupError::Unavailable));
        if matches!(result, Err(GroupError::Unavailable)) {
            self.counters.unavailable.fetch_add(1, Relaxed);
        }
        result
    }
}

/// An upload that has room in the database. However it ends, dropping this
/// gives it up. That does nothing to one that was posted.
struct Upload {
    id: i64,
    queue: mpsc::Sender<Job>,
    runtime: Handle,
}

impl Drop for Upload {
    fn drop(&mut self) {
        let (id, queue) = (self.id, self.queue.clone());
        self.runtime.spawn(async move {
            let step = Box::new(move |store: &mut Store, _| {
                // Should this fail, its time runs out, or the next start does it.
                let _ = store.drop_upload(id);
                None
            });
            let _ = queue.send(Job::Media(step)).await;
        });
    }
}

/// Takes an upload: the request, Ready, the still, the file, the answer.
/// A refusal does not wait for the last chunk.
pub(super) async fn receive(socket: &mut WebSocket, groups: &Groups, signed: Signed) -> Option<()> {
    let FileAction::UploadMedia { nonce, .. } = &signed.request.action else {
        return None;
    };
    let nonce = nonce.clone();
    let signed = Arc::new(signed);
    let begun = match begin(groups, &signed).await {
        Ok(begun) => begun,
        Err(error) => return send(socket, FileResponse::Error { error }, STALL).await,
    };
    send(socket, FileResponse::Ready, STALL).await?;
    let incoming = Incoming {
        socket,
        groups,
        signed: &signed,
        id: begun.0.as_ref().map(|upload| upload.id),
        pace: Pace::new(Instant::now()),
        digest: Sha256::new(),
    };
    let error = match incoming.take().await {
        Ok(()) => return send(socket, FileResponse::Stored { nonce }, STALL).await,
        Err(error) => error,
    };
    drop(begun);
    send(socket, FileResponse::Error { error }, STALL).await?;
    // Closing at once would reset the connection of somebody who is still
    // sending, and the reason could be lost with it.
    let ignore = async { while let Some(Ok(_)) = socket.recv().await {} };
    timeout(STALL, ignore).await.ok()
}

type Begun = (Option<Upload>, OwnedSemaphorePermit, Lease);

/// Without an Upload, a post with this nonce is there already.
async fn begin(groups: &Groups, signed: &Arc<Signed>) -> Result<Begun, GroupError> {
    let slot = groups.media.slot()?;
    let (request, total) = (signed.clone(), groups.media.total);
    let (queue, runtime) = (groups.queue.clone(), Handle::current());
    let upload = groups
        .step(move |store, now| {
            let id = store.reserve_media(&request, total, now)?;
            // Made here, so that it is given up even if nobody takes the answer.
            Ok(id.map(|id| Upload { id, queue, runtime }))
        })
        .await?;
    // Only now, as for other files: the account is known to be the sender's.
    let lease = groups.media.lease(signed)?;
    Ok((upload, slot, lease))
}

/// The bytes of an upload on their way in.
struct Incoming<'a> {
    socket: &'a mut WebSocket,
    groups: &'a Groups,
    signed: &'a Arc<Signed>,
    /// None for a repeated send. Then nothing is stored.
    id: Option<i64>,
    pace: Pace,
    /// Everything that was said and sent, so that only the same upload repeats it.
    digest: Sha256,
}

impl Incoming<'_> {
    async fn take(mut self) -> Result<(), GroupError> {
        let action = &self.signed.request.action;
        let FileAction::UploadMedia {
            name, size, poster, ..
        } = action
        else {
            return Err(GroupError::Invalid);
        };
        let said = serde_json::to_vec(action).map_err(|_| GroupError::Invalid)?;
        self.digest.update(said);
        if *poster > 0 {
            let mut sent = Vec::with_capacity(*poster as usize);
            let mut progress = Progress::Receiving(*poster as usize);
            while progress != Progress::Complete {
                sent.extend_from_slice(&self.chunk(&mut progress).await?);
            }
            let still = tokio::task::spawn_blocking(move || media::still(&sent))
                .await
                .map_err(|_| GroupError::Unavailable)??;
            self.keep(0, still).await?;
        }
        let mut cleaner = Cleaner::new(media::container(name)?, *size);
        let mut progress = Progress::Receiving(*size as usize);
        let mut part = 1;
        let mut held = vec![];
        while progress != Progress::Complete {
            let chunk = self.chunk(&mut progress).await?;
            cleaner.push(&chunk, &mut held)?;
            if held.len() >= PART {
                let rest = held.split_off(PART);
                self.keep(part, held).await?;
                part += 1;
                held = rest;
            }
        }
        cleaner.finish()?;
        if !held.is_empty() {
            self.keep(part, held).await?;
        }
        let arrived = Arrived {
            id: self.id,
            digest: self.digest.finalize().into(),
        };
        let signed = self.signed.clone();
        self.groups
            .change(move |store, now| Ok(((), store.publish_media(&signed, &arrived, now)?)))
            .await
    }

    /// The next chunk of somebody who is fast enough and may still send.
    async fn chunk(&mut self, progress: &mut Progress) -> Result<Bytes, GroupError> {
        let chunk = next_chunk(self.socket, progress).await?;
        let now = Instant::now();
        if now > self.pace.limit(chunk.len()) {
            return Err(GroupError::Unavailable);
        }
        if self.pace.check(now) {
            let signed = self.signed.clone();
            let check = self.groups.step(move |store, _| store.may_send(&signed));
            check.await?;
        }
        self.digest.update(&chunk);
        Ok(chunk)
    }

    /// Stores a part. A repeated send only shows that it may still go on.
    async fn keep(&mut self, part: u32, bytes: Vec<u8>) -> Result<(), GroupError> {
        let (signed, id) = (self.signed.clone(), self.id);
        self.groups
            .step(move |store, now| match id {
                Some(id) => store.add_media_part(&signed, id, part, &bytes, now),
                None => store.may_send(&signed),
            })
            .await
    }
}

/// Sends the voice message or video that `head` announces. Every part is read
/// as a request of its own, so an error takes the place of the next chunk once
/// the message or the access to it is gone.
pub(super) async fn stream(
    socket: &mut WebSocket,
    groups: &Groups,
    signed: Signed,
    head: FileResponse,
) -> Option<()> {
    let FileResponse::Media { size, .. } = head else {
        return None;
    };
    let slots = groups.media.slot();
    let (_slot, _lease) = match slots.and_then(|slot| Ok((slot, groups.media.lease(&signed)?))) {
        Ok(slots) => slots,
        Err(error) => return send(socket, FileResponse::Error { error }, STALL).await,
    };
    send(socket, head, STALL).await?;
    let signed = Arc::new(signed);
    let mut pace = Pace::new(Instant::now());
    let mut left = size as usize;
    for part in 1.. {
        if left == 0 {
            break;
        }
        let request = signed.clone();
        let read = groups.step(move |store, now| store.read_media_part(&request, part, now));
        match read.await {
            Ok(bytes) => {
                left = left.saturating_sub(bytes.len());
                let limit = pace.limit(bytes.len());
                timeout_at(limit, send_chunks(socket, bytes)).await.ok()??;
            }
            Err(error) => return send(socket, FileResponse::Error { error }, STALL).await,
        }
    }
    Some(())
}

#[test]
fn a_transfer_that_only_trickles_ends_after_about_three_minutes() {
    let start = Instant::now();
    let at = |seconds: u64| start + Duration::from_secs(seconds);
    let mut pace = Pace::new(start);
    // A chunk every 14 seconds, which no wait for a single one would notice.
    let end = (1..)
        .map(|n| at(14 * n))
        .find(|now| *now > pace.limit(CHUNK));
    assert_eq!(end, Some(at(196)));
}

#[test]
fn a_slow_line_gets_all_the_time_for_its_bytes_as_they_pass() {
    let start = Instant::now();
    let mut pace = Pace::new(start);
    let mut seconds = 0;
    for _ in 0..MAX_MEDIA / 25_000 {
        seconds += 1;
        let limit = pace.limit(25_000);
        assert_eq!(limit, start + Duration::from_secs(180 + seconds));
    }
}

#[test]
fn a_slow_sender_is_checked_again_every_15_seconds() {
    let start = Instant::now();
    let mut pace = Pace::new(start);
    let checks = [0, 14, 15, 16, 29, 30, 50, 64, 65]
        .into_iter()
        .filter(|seconds| pace.check(start + Duration::from_secs(*seconds)));
    assert_eq!(checks.collect::<Vec<_>>(), [15, 30, 50, 65]);
}

#[test]
fn the_setting_is_in_megabytes_and_has_a_default_and_an_end() {
    let bytes = |value: &str| total(Some(value.into())).ok();
    assert_eq!(total(None).unwrap(), 1024 << 20);
    assert_eq!(bytes(""), Some(1024 << 20));
    assert_eq!(bytes("0"), Some(0));
    assert_eq!(bytes("16384"), Some(16384 << 20));
    for wrong in ["16385", "-1", "1.5", "1 GB", " 5", "99999999999999999999"] {
        let error = total(Some(wrong.into())).unwrap_err().to_string();
        assert_eq!(error, "GROUPS_MEDIA_MB must be between 0 and 16384");
    }
}

#[test]
fn a_server_announces_the_largest_file_it_can_ever_take() {
    let size = |megabytes: u64| Transfers::new(megabytes << 20).limits().map(|l| l.size);
    let still = PART as u32;
    assert_eq!(size(0), None);
    assert_eq!(size(1), Some((1 << 20) - still));
    assert_eq!(size(50), Some(MAX_MEDIA - still));
    assert_eq!(size(51), Some(MAX_MEDIA));
    assert_eq!(size(16384), Some(MAX_MEDIA));
}
