//! Authenticated private groups use a separate socket. The initial presence
//! challenge and hello use the groups context, then requests are correlated
//! with responses by a client-selected request ID scoped to that socket.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use ts_rs::TS;

pub const IDENTITY_CONTEXT_GROUPS: &str = "groups";
pub const MIN_GROUP_INVITE_TTL_SECONDS: u32 = 60;
pub const MAX_GROUP_INVITE_TTL_SECONDS: u32 = 604_800;
pub const MAX_GROUP_NAME_CHARS: usize = 48;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema, TS)]
#[serde(rename_all = "camelCase")]
pub enum GroupRole {
    Owner,
    Moderator,
    Member,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema, TS)]
#[serde(rename_all = "camelCase")]
pub enum NotificationMode {
    All,
    Mentions,
    Muted,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema, TS)]
#[serde(rename_all = "camelCase")]
pub enum ChannelKind {
    Text,
    Voice,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema, TS)]
pub struct GroupChannel {
    pub id: String,
    pub name: String,
    pub kind: ChannelKind,
    // Text channels only. A count of 100 represents 100 or more.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub unread: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub mentions: Option<u32>,
    #[serde(
        default,
        rename = "notificationMode",
        skip_serializing_if = "Option::is_none"
    )]
    #[ts(optional)]
    pub notification_mode: Option<NotificationMode>,
    // Per-subscription change counter for desktop alerts. Never a database cursor.
    #[serde(
        default,
        rename = "alertRevision",
        skip_serializing_if = "Option::is_none"
    )]
    #[ts(optional)]
    pub alert_revision: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema, TS)]
pub struct GroupMember {
    pub code: String,
    pub role: GroupRole,
    // Only the caller's outgoing block, never the peer's private choice.
    #[serde(default)]
    pub blocked: bool,
    #[serde(default)]
    pub online: bool,
    #[serde(
        default,
        rename = "voiceChannelId",
        skip_serializing_if = "Option::is_none"
    )]
    #[ts(optional)]
    pub voice_channel_id: Option<String>,
}

/// Revocation metadata only. A snapshot never contains an invite token.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema, TS)]
#[serde(rename_all = "camelCase")]
pub struct GroupInvite {
    pub id: String,
    // Unix time in seconds.
    #[ts(type = "number")]
    pub expires_at: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema, TS)]
#[serde(rename_all = "camelCase")]
pub enum DirectState {
    Incoming,
    Outgoing,
    Active,
    Archived,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema, TS)]
pub struct DirectConversation {
    pub peer: String,
    pub state: DirectState,
    #[serde(default, rename = "endedAt", skip_serializing_if = "Option::is_none")]
    #[ts(optional, type = "number")]
    pub ended_at: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema, TS)]
pub struct GroupSnapshot {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub direct: Option<DirectConversation>,
    // Only present when the server has a private voice backend configured.
    #[serde(
        default,
        rename = "voiceEnabled",
        skip_serializing_if = "Option::is_none"
    )]
    #[ts(optional)]
    pub voice_enabled: Option<bool>,
    #[serde(default, rename = "showPresence")]
    pub show_presence: bool,
    #[serde(default, rename = "showVoice", skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub show_voice: Option<bool>,
    pub id: String,
    pub name: String,
    pub channels: Vec<GroupChannel>,
    pub members: Vec<GroupMember>,
    pub bans: Vec<String>,
    pub invites: Vec<GroupInvite>,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema, TS)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GroupRequest {
    pub request_id: u32,
    // Full public key of the account whose device grant must be checked.
    // Omission always addresses the socket's own identity.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub acting_for: Option<String>,
    pub command: GroupCommand,
}

/// Each file transfer uses a fresh authenticated group socket. The initial
/// text request and response are followed by bounded binary chunks only
/// after Ready or Content. There are no download URLs or bearer tokens.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema, TS)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FileRequest {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub acting_for: Option<String>,
    pub group_id: String,
    pub channel_id: String,
    pub action: FileAction,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema, TS)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum FileAction {
    Upload {
        name: String,
        size: u32,
        nonce: String,
        body: String,
    },
    Fetch {
        message_id: String,
        preview: bool,
    },
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema, TS)]
#[serde(rename_all = "camelCase")]
pub enum FileKind {
    Png,
    Jpeg,
    Text,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema, TS)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum FileResponse {
    Ready,
    Stored {
        nonce: String,
    },
    Content {
        kind: FileKind,
        name: String,
        size: u32,
    },
    Error {
        error: GroupError,
    },
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema, TS)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum Attachment {
    Available {
        kind: FileKind,
        name: String,
        size: u32,
        #[ts(type = "number")]
        expires_at: u64,
    },
    Expired,
}

/// At most one choice per account on each live message revision.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema, TS)]
#[serde(rename_all = "camelCase")]
pub enum Reaction {
    Like,
    Love,
    Laugh,
    Celebrate,
    Surprised,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema, TS)]
pub struct ReactionCount {
    pub reaction: Reaction,
    pub count: u32,
    pub mine: bool,
}

/// Reference to the exact version seen when composing a reply.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema, TS)]
pub struct ReplyTarget {
    pub id: String,
    pub revision: u32,
}

/// Computed for each reader. Hidden targets reveal neither ID nor author.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema, TS)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum ReplyPreview {
    Visible { author: String, excerpt: String },
    Unavailable,
}

/// A retained text-channel message. Opaque IDs are pagination cursors.
/// Author is the selected account, never the underlying signing device.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema, TS)]
#[serde(rename_all = "camelCase")]
pub struct ChannelMessage {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub attachment: Option<Attachment>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub reactions: Option<Vec<ReactionCount>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub reply: Option<ReplyPreview>,
    pub id: String,
    pub author: String,
    pub body: String,
    #[ts(type = "number")]
    pub sent_at: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub unread: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub mentioned: Option<bool>,
    // Absent on pre-edit servers. Zero denotes an original post.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub revision: Option<u32>,
}

impl std::fmt::Debug for ChannelMessage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ChannelMessage { .. }")
    }
}

/// The verified socket signer acts only for itself or an authorized account.
/// A command's code identifies the target of a membership operation.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema, TS)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum GroupCommand {
    SetNotifications {
        group_id: String,
        channel_id: String,
        mode: NotificationMode,
    },
    RequestDirect {
        group_id: String,
        code: String,
    },
    AcceptDirect {
        id: String,
    },
    EndDirect {
        id: String,
    },
    EraseArchive {
        id: String,
    },
    DismissDirect {
        id: String,
    },
    EditMessage {
        group_id: String,
        channel_id: String,
        message_id: String,
        revision: u32,
        body: String,
    },
    DeleteMessage {
        group_id: String,
        channel_id: String,
        message_id: String,
        revision: u32,
    },
    MarkRead {
        group_id: String,
        channel_id: String,
        through: String,
    },
    PostMessage {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        reply_to: Option<ReplyTarget>,
        group_id: String,
        channel_id: String,
        nonce: String,
        body: String,
    },
    History {
        group_id: String,
        channel_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        before: Option<String>,
    },
    SetReaction {
        group_id: String,
        channel_id: String,
        message_id: String,
        revision: u32,
        reaction: Reaction,
        active: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        before: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        query: Option<String>,
    },
    SearchMessages {
        query: String,
        group_id: String,
        channel_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        before: Option<String>,
    },
    JoinVoice {
        group_id: String,
        channel_id: String,
    },
    RefreshVoice,
    LeaveVoice,
    SetPresence {
        group_id: String,
        visible: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        include_voice: Option<bool>,
    },
    ListBlocks,
    Block {
        code: String,
    },
    Unblock {
        code: String,
    },
    IssueRecovery,
    Recover {
        token: String,
    },
    ListDevices,
    LinkDevice {
        public_key: String,
    },
    RevokeDevice {
        public_key: String,
    },
    List,
    Create {
        name: String,
    },
    Rename {
        group_id: String,
        name: String,
    },
    Delete {
        group_id: String,
    },
    CreateChannel {
        group_id: String,
        name: String,
        kind: ChannelKind,
    },
    RenameChannel {
        group_id: String,
        channel_id: String,
        name: String,
    },
    DeleteChannel {
        group_id: String,
        channel_id: String,
    },
    SetRole {
        group_id: String,
        code: String,
        role: GroupRole,
    },
    Transfer {
        group_id: String,
        code: String,
    },
    Kick {
        group_id: String,
        code: String,
    },
    Ban {
        group_id: String,
        code: String,
    },
    Unban {
        group_id: String,
        code: String,
    },
    Leave {
        group_id: String,
    },
    CreateInvite {
        group_id: String,
        ttl_seconds: u32,
    },
    RevokeInvite {
        group_id: String,
        invite_id: String,
    },
    Redeem {
        token: String,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema, TS)]
#[serde(rename_all = "camelCase")]
pub enum GroupError {
    Invalid,
    Forbidden,
    NotFound,
    Conflict,
    LimitReached,
    InvalidInvite,
    Unavailable,
    RateLimited,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema, TS)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum GroupReply {
    Messages {
        #[serde(rename = "groupId")]
        group_id: String,
        #[serde(rename = "channelId")]
        channel_id: String,
        messages: Vec<ChannelMessage>,
        #[serde(rename = "hasOlder")]
        has_older: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        ack: Option<String>,
    },
    VoiceRefreshed {
        #[serde(rename = "serverTimestamp")]
        server_timestamp: String,
        ice: crate::IceConfiguration,
    },
    VoiceJoined {
        #[serde(
            rename = "serverTimestamp",
            default,
            skip_serializing_if = "Option::is_none"
        )]
        #[ts(optional)]
        server_timestamp: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        ice: Option<crate::IceConfiguration>,
        token: String,
        #[serde(rename = "channelId")]
        channel_id: String,
        #[serde(rename = "groupId")]
        group_id: String,
    },
    Blocks {
        codes: Vec<String>,
    },
    RecoveryIssued {
        token: String,
    },
    Recovered {
        #[serde(rename = "publicKey")]
        public_key: String,
    },
    Devices {
        #[serde(rename = "publicKeys")]
        public_keys: Vec<String>,
    },
    Snapshot {
        groups: Vec<GroupSnapshot>,
    },
    InviteCreated {
        groups: Vec<GroupSnapshot>,
        #[serde(rename = "inviteId")]
        invite_id: String,
        token: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema, TS)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum GroupResult {
    Ok { reply: GroupReply },
    Error { error: GroupError },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema, TS)]
#[serde(rename_all = "camelCase")]
pub struct GroupResponse {
    pub request_id: u32,
    pub result: GroupResult,
}

// Keep bearer codes, account selections and membership details out of
// diagnostic formatting, including nested request/response debug output.
impl std::fmt::Debug for GroupRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GroupRequest")
            .field("request_id", &self.request_id)
            .finish_non_exhaustive()
    }
}

impl std::fmt::Debug for GroupCommand {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("GroupCommand { .. }")
    }
}

impl std::fmt::Debug for GroupReply {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("GroupReply { .. }")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn group_identity_proofs_are_scoped_to_the_group_socket() {
        let payload = |context| crate::identity_challenge_payload(context, "example.org", "nonce");
        assert_eq!(
            payload(IDENTITY_CONTEXT_GROUPS),
            "clarity-identity:v1:groups:example.org:nonce"
        );
        for other in [
            crate::IDENTITY_CONTEXT_PRESENCE,
            crate::IDENTITY_CONTEXT_ROOM_AUTH,
        ] {
            assert_ne!(payload(IDENTITY_CONTEXT_GROUPS), payload(other));
        }
    }

    #[test]
    fn group_commands_use_camel_case_and_reject_unspecified_actor_fields() {
        let mut request = json!({
            "requestId": 3,
            "command": {"type":"createInvite", "groupId":"g", "ttlSeconds": 60}
        });
        let decoded: GroupRequest = serde_json::from_value(request.clone()).unwrap();
        assert_eq!(serde_json::to_value(decoded).unwrap(), request);
        request["command"]["actor"] = json!("not-the-socket-identity");
        assert!(serde_json::from_value::<GroupRequest>(request).is_err());
    }

    #[test]
    fn diagnostics_omit_recovery_credentials_and_account_keys() {
        let command = GroupCommand::Recover {
            token: "secret".into(),
        };
        let request = GroupRequest {
            command: command.clone(),
            acting_for: Some("private-account".into()),
            request_id: 42,
        };
        let reply = GroupResult::Ok {
            reply: GroupReply::RecoveryIssued {
                token: "secret".into(),
            },
        };
        let debug = format!("{command:?} {request:?} {reply:?}");
        assert!(!debug.contains("secret") && !debug.contains("private-account"));
    }

    #[test]
    fn rejected_invites_correlate_without_echoing_the_token() {
        let error = GroupResponse {
            request_id: 9,
            result: GroupResult::Error {
                error: GroupError::InvalidInvite,
            },
        };
        assert_eq!(
            serde_json::to_value(error).unwrap(),
            json!({"requestId":9, "result":{"type":"error", "error":"invalidInvite"}})
        );
    }
}
