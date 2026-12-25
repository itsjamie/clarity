//! One authenticated socket per selected device and group account.
use super::{
    Answer, NoSocket, PresenceConfig, Pulse, Socket, authenticate_with_limits, group_reply,
};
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

/// Ordinary sessions start Inactive. An alert List starts Opening and
/// only Conflict enters Standby. The first subsequent push releases
/// the baseline sender exactly once. Other replies while Opening and
/// promotion end in Inactive. Dropping the socket retires the sender.
enum Handoff<T> {
    Inactive,
    Opening(T),
    Standby(T),
}

impl<T> Handoff<T> {
    fn reply(&mut self, reply: &Reply) {
        *self = match std::mem::replace(self, Self::Inactive) {
            Self::Opening(sender) if matches!(reply, Err(GroupError::Conflict)) => {
                Self::Standby(sender)
            }
            Self::Opening(_) => Self::Inactive,
            other => other,
        };
    }

    fn promote(&mut self) -> Option<T> {
        match std::mem::replace(self, Self::Inactive) {
            Self::Standby(sender) => Some(sender),
            other => {
                *self = other;
                None
            }
        }
    }
}

/// Why a session is over.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SessionEnd {
    /// The server has no groups. They work once its owner turns them on.
    NotEnabled,
    Closed(GroupError),
}

impl From<GroupError> for SessionEnd {
    fn from(error: GroupError) -> Self {
        Self::Closed(error)
    }
}

/// One outstanding command at a time. The worker owns the authenticated
/// socket. While idle it pings, so a connection that died without closing
/// ends the session and lets alerts reconnect. Dropping the handle cancels even a pending dial or write.
/// Notifications only wake the owner, never publish data from a prior socket.
pub struct GroupSession {
    told: watch::Receiver<Told>,
    roster: watch::Receiver<Option<Vec<GroupSnapshot>>>,
    preview: watch::Receiver<Option<Vec<GroupSnapshot>>>,
    promotion: Option<oneshot::Receiver<Vec<GroupSnapshot>>>,
    sender: mpsc::Sender<Request>,
    worker: JoinHandle<()>,
    ended: Shared<oneshot::Receiver<SessionEnd>>,
}

/// The latest value if it is new, even after the worker has ended.
/// `Receiver::has_changed` reports an error then and would hide it.
fn unseen<T: Clone>(updates: &mut watch::Receiver<T>) -> Option<T> {
    let latest = updates.borrow_and_update();
    latest.has_changed().then(|| latest.clone())
}

impl Drop for GroupSession {
    fn drop(&mut self) {
        self.worker.abort();
    }
}

/// Each socket starts Waiting. Its matching command replies select Allowed,
/// Restricted or Legacy (permission omitted). Linked devices stay Restricted.
/// Pushes never change permission. Dropping the socket retires all states.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Creation {
    Waiting,
    Allowed,
    Restricted,
    Legacy,
}
impl Creation {
    fn reply(linked: bool, permission: Option<bool>) -> Self {
        match (linked, permission) {
            (true, _) | (_, Some(false)) => Self::Restricted,
            (false, Some(true)) => Self::Allowed,
            (false, None) => Self::Legacy,
        }
    }
}

/// What the answers on this socket say about the server beside their results.
#[derive(Clone, Copy)]
struct Told {
    creation: Creation,
    links: bool,
}

impl Told {
    const NOTHING: Self = Self {
        creation: Creation::Waiting,
        links: false,
    };
}

#[cfg(test)]
impl GroupSession {
    /// A session for the tests of a call. It renews access to the channel and
    /// answers nothing else.
    pub(crate) fn stand_in(ice: clarity_protocol::IceConfiguration) -> Self {
        let (sender, mut requests) = mpsc::channel::<Request>(1);
        let (_, roster) = watch::channel(None);
        let (_, told) = watch::channel(Told::NOTHING);
        let (_, ended) = oneshot::channel();
        let worker = tokio::spawn(async move {
            while let Some((GroupCommand::RefreshVoice, reply)) = requests.recv().await {
                let _ = reply.send(Ok(GroupReply::VoiceRefreshed {
                    ice: ice.clone(),
                    server_timestamp: String::new(),
                }));
            }
        });
        Self {
            told,
            preview: roster.clone(),
            promotion: None,
            roster,
            sender,
            worker,
            ended: ended.shared(),
        }
    }
}

impl GroupSession {
    pub fn show_create_group(&self) -> bool {
        matches!(
            self.told.borrow().creation,
            Creation::Allowed | Creation::Legacy
        )
    }

    /// The server knows links into groups and codes for devices. It says so
    /// with its first answer, and an older one never does.
    pub fn links(&self) -> bool {
        self.told.borrow().links
    }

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
        let (tell, told) = watch::channel(Told::NOTHING);
        let (handoff, promotion) = if alerts {
            let (tx, rx) = oneshot::channel();
            (Handoff::Opening(tx), Some(rx))
        } else {
            (Handoff::Inactive, None)
        };
        let (finish, ended) = oneshot::channel();
        let worker = rt.spawn(async move {
            // Spawned workers do not inherit the caller's trace suppression.
            // Group frames contain invitation, recovery and voice credentials.
            let reason = serve(config, primary, receiver, updates, &wake, handoff, tell)
                .with_subscriber(tracing::subscriber::NoSubscriber::default())
                .await;
            let _ = finish.send(reason);
            wake();
        });
        Self {
            told,
            preview: roster.clone(),
            promotion,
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

    /// After an alert List conflict, take the silent baseline before
    /// consuming the latest roster. A delayed frame can receive both.
    pub fn take_promotion(&mut self) -> Option<Vec<GroupSnapshot>> {
        self.promotion.as_mut()?.try_recv().ok()
    }

    /// Consume at most the latest update from this socket.
    pub fn take_roster(&mut self) -> Option<Vec<GroupSnapshot>> {
        let groups = unseen(&mut self.roster)?;
        self.preview.clone_from(&self.roster);
        groups
    }

    /// A push can arrive just after a reply that the UI has yet to poll.
    /// Preview each change once without consuming it ahead of its reply.
    pub fn pending_roster(&mut self) -> Option<Vec<GroupSnapshot>> {
        unseen(&mut self.preview)?
    }

    pub fn is_closed(&self) -> bool {
        self.sender.is_closed()
    }

    pub async fn closed(&self) -> GroupError {
        match self.ended.clone().await {
            Ok(SessionEnd::Closed(error)) => error,
            Ok(SessionEnd::NotEnabled) | Err(_) => GroupError::Unavailable,
        }
    }

    /// Why it is over, once it is. Everything the worker sent has arrived
    /// by then.
    pub fn ended(&self) -> Option<SessionEnd> {
        let lost = SessionEnd::Closed(GroupError::Unavailable);
        Some(self.ended.clone().now_or_never()?.unwrap_or(lost))
    }
}

async fn serve(
    mut config: PresenceConfig,
    primary: Option<[u8; 32]>,
    requests: mpsc::Receiver<Request>,
    updates: watch::Sender<Option<Vec<GroupSnapshot>>>,
    wake: &(impl Fn() + Sync),
    handoff: Handoff<oneshot::Sender<Vec<GroupSnapshot>>>,
    tell: watch::Sender<Told>,
) -> SessionEnd {
    let alerts = matches!(handoff, Handoff::Opening(_));
    config.url.push_str("?watch=roster&archives=1");
    let socket = match timeout(DEADLINE, authenticate_with_limits(config, None, alerts)).await {
        Ok(Ok(socket)) => socket,
        Ok(Err(NoSocket::NotEnabled)) => return SessionEnd::NotEnabled,
        Ok(Err(NoSocket::Unavailable)) | Err(_) => return GroupError::Unavailable.into(),
    };
    answer(socket, primary, requests, updates, wake, handoff, tell)
        .await
        .into()
}

/// Carries commands and pushes until the socket ends, and says why it did.
async fn answer(
    mut socket: Socket,
    primary: Option<[u8; 32]>,
    mut requests: mpsc::Receiver<Request>,
    updates: watch::Sender<Option<Vec<GroupSnapshot>>>,
    wake: &(impl Fn() + Sync),
    mut handoff: Handoff<oneshot::Sender<Vec<GroupSnapshot>>>,
    tell: watch::Sender<Told>,
) -> GroupError {
    let mut pulse = Pulse::new();
    for id in 1..=u32::MAX {
        let (command, mut reply) = loop {
            tokio::select! {
                _ = pulse.due() => {
                    if !pulse.check(&mut socket).await {
                        return GroupError::Unavailable;
                    }
                }
                frame = socket.next() => match frame {
                    // Tungstenite automatically queues the matching pong.
                    Some(Ok(Message::Ping(_) | Message::Pong(_))) => pulse.heard(),
                    Some(Ok(Message::Text(text))) => {
                        pulse.heard();
                        let Ok(GroupResponse {
                            request_id: 0,
                            result: GroupResult::Ok { reply: GroupReply::Snapshot { groups } },
                            ..
                        }) = serde_json::from_str(&text) else {
                            return GroupError::Unavailable;
                        };
                        if let Some(baseline) = handoff.promote() {
                            let _ = baseline.send(groups.clone());
                        }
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
            Ok(Ok(Answer {
                result,
                can_create,
                links,
            })) => {
                let creation = Creation::reply(primary.is_some(), can_create);
                tell.send_replace(Told { creation, links });
                result
            }
            Ok(Err(reason)) => {
                if reason == GroupError::Forbidden {
                    let _ = reply.send(Err(reason));
                }
                return reason;
            }
            Err(_) => return GroupError::Unavailable,
        };
        pulse.heard();
        if matches!(
            result,
            Ok(GroupReply::Snapshot { .. } | GroupReply::InviteCreated { .. })
        ) {
            updates.send_replace(None);
        }
        handoff.reply(&result);
        if reply.send(result).is_err() {
            return GroupError::Unavailable;
        }
        wake();
    }
    GroupError::Unavailable
}

#[test]
fn only_a_standby_alert_session_preserves_the_first_push_once() {
    let mut regular = Handoff::<u8>::Inactive;
    regular.reply(&Err(GroupError::Conflict));
    assert_eq!(regular.promote(), None);
    let mut owner = Handoff::Opening(1);
    owner.reply(&Ok(GroupReply::Snapshot { groups: vec![] }));
    assert!(matches!(owner, Handoff::Inactive));
    assert_eq!(owner.promote(), None);
    let mut standby = Handoff::Opening(2);
    assert_eq!(standby.promote(), None);
    standby.reply(&Err(GroupError::Conflict));
    assert_eq!(standby.promote(), Some(2));
    assert_eq!(standby.promote(), None);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_last_roster_outlives_the_worker_and_is_taken_once() {
        let (updates, mut roster) = watch::channel(None);
        assert_eq!(unseen(&mut roster), None);
        updates.send_replace(Some(1));
        drop(updates);
        assert_eq!(unseen(&mut roster), Some(Some(1)));
        assert_eq!(unseen(&mut roster), None);
    }
}
#[test]
fn creation_permission_is_scoped_to_the_primary_socket() {
    for permission in [None, Some(true), Some(false)] {
        assert_eq!(Creation::reply(true, permission), Creation::Restricted);
    }
    assert_eq!(Creation::reply(false, None), Creation::Legacy);
    assert_eq!(Creation::reply(false, Some(false)), Creation::Restricted);
    assert_eq!(Creation::reply(false, Some(true)), Creation::Allowed);
}
