//! One authenticated socket per selected device and group account.
use super::{PresenceConfig, authenticate_with_limits, group_reply};
use clarity_protocol::{
    GroupCommand, GroupError, GroupReply, GroupResponse, GroupResult, GroupSnapshot,
};
use futures_util::{FutureExt, StreamExt, future::Shared};
use std::time::Duration;
use tokio::{
    runtime::Handle,
    sync::{mpsc, oneshot, watch},
    task::JoinHandle,
    time::timeout,
};
use tokio_tungstenite::tungstenite::Message;
use tracing::instrument::WithSubscriber;

const DEADLINE: Duration = Duration::from_secs(15);
type Reply = Result<GroupReply, GroupError>;
type Request = (GroupCommand, oneshot::Sender<Reply>);

/// One outstanding command at a time. The worker owns the authenticated
/// socket. Dropping the handle cancels even a pending dial or write.
/// Notifications only wake the owner, never publish data from a prior socket.
pub struct GroupSession {
    roster: watch::Receiver<Option<Vec<GroupSnapshot>>>,
    preview: watch::Receiver<Option<Vec<GroupSnapshot>>>,
    sender: mpsc::Sender<Request>,
    worker: JoinHandle<()>,
    ended: Shared<oneshot::Receiver<GroupError>>,
}

impl Drop for GroupSession {
    fn drop(&mut self) {
        self.worker.abort();
    }
}

impl GroupSession {
    pub fn start(
        rt: &Handle,
        config: PresenceConfig,
        primary: Option<[u8; 32]>,
        wake: impl Fn() + Send + Sync + 'static,
    ) -> Self {
        Self::spawn(rt, config, primary, wake, false)
    }

    /// Dedicated, single-List subscription. Conflict means a linked desktop
    /// already owns notifications. Stay connected for a silent takeover.
    pub fn start_alerts(
        rt: &Handle,
        config: PresenceConfig,
        primary: Option<[u8; 32]>,
        wake: impl Fn() + Send + Sync + 'static,
    ) -> Self {
        Self::spawn(rt, config, primary, wake, true)
    }

    fn spawn(
        rt: &Handle,
        config: PresenceConfig,
        primary: Option<[u8; 32]>,
        wake: impl Fn() + Send + Sync + 'static,
        alerts: bool,
    ) -> Self {
        let (sender, receiver) = mpsc::channel(1);
        let (updates, roster) = watch::channel(None);
        let (finish, ended) = oneshot::channel();
        let worker = rt.spawn(async move {
            // Spawned workers do not inherit the caller's trace suppression.
            // Group frames contain invitation, recovery and voice credentials.
            let reason = serve(config, primary, receiver, updates, &wake, alerts)
                .with_subscriber(tracing::subscriber::NoSubscriber::default())
                .await;
            let _ = finish.send(reason);
            wake();
        });
        Self {
            preview: roster.clone(),
            roster,
            sender,
            worker,
            ended: ended.shared(),
        }
    }

    pub fn submit(
        &self,
        command: GroupCommand,
        reply: oneshot::Sender<Reply>,
    ) -> Result<(), GroupError> {
        self.sender
            .try_send((command, reply))
            .map_err(|_| GroupError::Unavailable)
    }

    /// Consume at most the latest update from this socket.
    pub fn take_roster(&mut self) -> Option<Vec<GroupSnapshot>> {
        if self.roster.has_changed().ok()? {
            let groups = self.roster.borrow_and_update().clone();
            self.preview.clone_from(&self.roster);
            groups
        } else {
            None
        }
    }

    /// A push can arrive just after a reply that the UI has yet to poll.
    /// Preview each change once without consuming it ahead of its reply.
    pub fn pending_roster(&mut self) -> Option<Vec<GroupSnapshot>> {
        if self.preview.has_changed().ok()? {
            self.preview.borrow_and_update().clone()
        } else {
            None
        }
    }

    pub fn is_closed(&self) -> bool {
        self.sender.is_closed()
    }

    pub async fn closed(&self) -> GroupError {
        self.ended.clone().await.unwrap_or(GroupError::Unavailable)
    }
}

async fn serve(
    mut config: PresenceConfig,
    primary: Option<[u8; 32]>,
    mut requests: mpsc::Receiver<Request>,
    updates: watch::Sender<Option<Vec<GroupSnapshot>>>,
    wake: &(impl Fn() + Sync),
    alerts: bool,
) -> GroupError {
    config.url.push_str("?watch=roster&archives=1");
    let Ok(Some(mut socket)) =
        timeout(DEADLINE, authenticate_with_limits(config, None, alerts)).await
    else {
        return GroupError::Unavailable;
    };
    for id in 1..=u32::MAX {
        let (command, mut reply) = loop {
            tokio::select! {
                frame = socket.next() => match frame {
                    // Tungstenite automatically queues the matching pong.
                    Some(Ok(Message::Ping(_) | Message::Pong(_))) => continue,
                    Some(Ok(Message::Text(text))) => {
                        let Ok(GroupResponse {
                            request_id: 0,
                            result: GroupResult::Ok { reply: GroupReply::Snapshot { groups } },
                        }) = serde_json::from_str(&text) else {
                            return GroupError::Unavailable;
                        };
                        updates.send_replace(Some(groups));
                        wake();
                    }
                    Some(Ok(message)) => return super::group_close(message),
                    _ => return GroupError::Unavailable,
                },
                request = requests.recv() => {
                    let Some(request) = request else { return GroupError::Unavailable };
                    break request;
                }
            }
        };
        let push = |groups| {
            updates.send_replace(Some(groups));
            wake();
        };
        let result = tokio::select! {
            biased;
            _ = reply.closed() => return GroupError::Unavailable,
            result = timeout(DEADLINE, group_reply(&mut socket, primary, id, command,Some(&push))) => result,
        };
        let result = match result {
            Ok(Ok(reply)) => reply,
            Ok(Err(reason)) => {
                if reason == GroupError::Forbidden {
                    let _ = reply.send(Err(reason));
                }
                return reason;
            }
            Err(_) => return GroupError::Unavailable,
        };
        if matches!(
            result,
            Ok(GroupReply::Snapshot { .. } | GroupReply::InviteCreated { .. })
        ) {
            updates.send_replace(None);
        }
        if reply.send(result).is_err() {
            return GroupError::Unavailable;
        }
        wake();
    }
    GroupError::Unavailable
}
