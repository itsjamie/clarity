//! One authenticated socket per selected device and group account.
use super::{PresenceConfig, authenticate_groups, group_reply};
use clarity_protocol::{GroupCommand, GroupError, GroupReply};
use futures_util::StreamExt;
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
        let worker = rt.spawn(async move {
            // Spawned workers do not inherit the caller's trace suppression.
            // Group frames contain invitation, recovery and voice credentials.
            serve(config, primary, receiver, &wake)
                .with_subscriber(tracing::subscriber::NoSubscriber::default())
                .await;
            wake();
        });
        Self { sender, worker }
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

    pub async fn closed(&self) {
        self.sender.closed().await
    }
}

async fn serve(
    config: PresenceConfig,
    primary: Option<[u8; 32]>,
    mut requests: mpsc::Receiver<Request>,
    wake: &(impl Fn() + Sync),
) {
    let Ok(Some(mut socket)) = timeout(DEADLINE, authenticate_groups(config)).await else {
        return;
    };
    for id in 1..=u32::MAX {
        let (command, mut reply) = loop {
            tokio::select! {
                frame = socket.next() => match frame {
                    // Tungstenite automatically queues the matching pong.
                    Some(Ok(Message::Ping(_) | Message::Pong(_))) => continue,
                    _ => return,
                },
                request = requests.recv() => {
                    let Some(request) = request else { return };
                    break request;
                }
            }
        };
        let result = tokio::select! {
            biased;
            _ = reply.closed() => return,
            result = timeout(DEADLINE, group_reply(&mut socket, primary, id, command)) => result,
        };
        let Ok(Some(result)) = result else { return };
        if reply.send(result).is_err() {
            return;
        }
        wake();
    }
}
