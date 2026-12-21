//! One authenticated socket per selected device and group account.
use super::{PresenceConfig, authenticate_groups, group_reply};
use clarity_protocol::{GroupCommand, GroupError, GroupReply};
use futures_util::{FutureExt, StreamExt, future::Shared};
use std::time::Duration;
use tokio::{
    runtime::Handle,
    sync::{mpsc, oneshot},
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
        let (sender, receiver) = mpsc::channel(1);
        let (finish, ended) = oneshot::channel();
        let worker = rt.spawn(async move {
            // Spawned workers do not inherit the caller's trace suppression.
            // Group frames contain invitation, recovery and voice credentials.
            let reason = serve(config, primary, receiver, &wake)
                .with_subscriber(tracing::subscriber::NoSubscriber::default())
                .await;
            let _ = finish.send(reason);
            wake();
        });
        Self {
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

    pub fn is_closed(&self) -> bool {
        self.sender.is_closed()
    }

    pub async fn closed(&self) -> GroupError {
        self.ended.clone().await.unwrap_or(GroupError::Unavailable)
    }
}

async fn serve(
    config: PresenceConfig,
    primary: Option<[u8; 32]>,
    mut requests: mpsc::Receiver<Request>,
    wake: &(impl Fn() + Sync),
) -> GroupError {
    let Ok(Some(mut socket)) = timeout(DEADLINE, authenticate_groups(config)).await else {
        return GroupError::Unavailable;
    };
    for id in 1..=u32::MAX {
        let (command, mut reply) = loop {
            tokio::select! {
                frame = socket.next() => match frame {
                    // Tungstenite automatically queues the matching pong.
                    Some(Ok(Message::Ping(_) | Message::Pong(_))) => continue,
                    Some(Ok(message)) => return super::group_close(message),
                    _ => return GroupError::Unavailable,
                },
                request = requests.recv() => {
                    let Some(request) = request else { return GroupError::Unavailable };
                    break request;
                }
            }
        };
        let result = tokio::select! {
            biased;
            _ = reply.closed() => return GroupError::Unavailable,
            result = timeout(DEADLINE, group_reply(&mut socket, primary, id, command)) => result,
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
        if reply.send(result).is_err() {
            return GroupError::Unavailable;
        }
        wake();
    }
    GroupError::Unavailable
}
