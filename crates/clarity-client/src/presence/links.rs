//! What a link needs from its server: the group that an invitation is for, and
//! the account that another device shares with this one.
//!
//! The codes never reach a log. Only the server of the user gets them, so a
//! redirect is not followed.
use super::{Answer, NoSocket, PresenceConfig, authenticate_groups, group_public_key, group_reply};
use crate::rooms::server_endpoints;
use clarity_protocol::{
    ApiError, ErrorCode, GroupCommand, GroupError, GroupReply, InvitationPreview, InvitationRequest,
};
use std::time::Duration;
use tokio::time::timeout;
use tracing::instrument::WithSubscriber;
use url::Url;

const DEADLINE: Duration = Duration::from_secs(15);

/// What the server says about the code of an invitation.
#[derive(Clone, PartialEq, Eq)]
pub enum Previewed {
    /// It lets somebody into this group.
    Offered(InvitationPreview),
    /// The server is from before it told. Joining finds out if the code works.
    Untold,
    /// It lets nobody in.
    Gone,
    /// The server can't be reached.
    Offline,
    /// The server has no answer now, but it may have one later.
    Busy,
}

/// Asks where an invitation leads. That needs no identity and uses nothing up.
pub async fn preview_invitation(server: &Url, code: String) -> Previewed {
    timeout(DEADLINE, preview(server, code))
        .with_subscriber(tracing::subscriber::NoSubscriber::default())
        .await
        .unwrap_or(Previewed::Offline)
}

async fn preview(server: &Url, code: String) -> Previewed {
    let (Ok(endpoints), Ok(url)) = (
        server_endpoints(server),
        server.join("/api/v1/groups/invitation"),
    ) else {
        return Previewed::Offline;
    };
    let client = reqwest::Client::builder().redirect(reqwest::redirect::Policy::none());
    let Ok(client) = client.build() else {
        return Previewed::Offline;
    };
    let request = client
        .post(url)
        .header("Origin", endpoints.origin)
        .json(&InvitationRequest { code });
    let Ok(response) = request.send().await else {
        return Previewed::Offline;
    };
    let status = response.status();
    let body = response.bytes().await.unwrap_or_default();
    if status.is_success() {
        // A proxy in front of the server may answer with a page of its own.
        return serde_json::from_slice(&body).map_or(Previewed::Busy, Previewed::Offered);
    }
    if status != reqwest::StatusCode::NOT_FOUND {
        return Previewed::Busy;
    }
    match serde_json::from_slice::<ApiError>(&body) {
        Ok(error) if error.code == ErrorCode::InvitationNotFound => Previewed::Gone,
        _ => Previewed::Untold,
    }
}

/// What became of the code of another device.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Redeemed {
    /// This device can use the groups of `account` from now on. `name` is what
    /// the person it belongs to goes by.
    Linked {
        account: [u8; 32],
        name: Option<String>,
    },
    Refused(GroupError),
    /// The server is from before it knew such codes, so it did not get this one.
    Outdated,
    /// The server can't be reached, so it did not get the code.
    Offline,
    /// The server may have used the code, and the answer got lost. The same
    /// code works again for this device.
    Lost,
}

/// Lets this device use the groups of the one that shows `code`. That happens
/// on a socket of its own, so a session with other groups goes on, and it
/// works for a device whose own account is refused. `name` is what this device
/// calls itself in the list of the other one.
pub async fn redeem_device_link(
    config: PresenceConfig,
    code: String,
    name: Option<String>,
) -> Redeemed {
    redeem(config, code, name)
        .with_subscriber(tracing::subscriber::NoSubscriber::default())
        .await
}

async fn redeem(config: PresenceConfig, code: String, name: Option<String>) -> Redeemed {
    let mut socket = match timeout(DEADLINE, authenticate_groups(config)).await {
        Ok(Ok(socket)) => socket,
        Ok(Err(NoSocket::NotEnabled | NoSocket::Unavailable)) | Err(_) => return Redeemed::Offline,
    };
    // Only an answer tells whether the server knows the codes, and a refusal
    // does too. An older one would close the socket on a code.
    let list = group_reply(&mut socket, None, 1, GroupCommand::List, None);
    match timeout(DEADLINE, list).await {
        Ok(Ok(Answer { links: true, .. })) => {}
        Ok(Ok(_)) => return Redeemed::Outdated,
        Ok(Err(_)) | Err(_) => return Redeemed::Offline,
    }
    let command = GroupCommand::RedeemDeviceLink { code, name };
    let answer = timeout(DEADLINE, group_reply(&mut socket, None, 2, command, None)).await;
    let Ok(Ok(Answer { result, .. })) = answer else {
        return Redeemed::Lost;
    };
    match result {
        Ok(GroupReply::DeviceLinked { public_key, name }) => match group_public_key(&public_key) {
            Some(account) => Redeemed::Linked { account, name },
            None => Redeemed::Lost,
        },
        Ok(_) => Redeemed::Lost,
        Err(error) => Redeemed::Refused(error),
    }
}
