//! Authenticated private groups use a separate socket. The initial presence
//! challenge and hello use the groups context, then requests are correlated
//! with responses by a client-selected request ID scoped to that socket.

use crate::{Media, MediaKind, MediaLimits};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use ts_rs::TS;

pub const IDENTITY_CONTEXT_GROUPS: &str = "groups";

/// An opt-in text frame on the native voice proxy, sent only to the screen
/// publisher. These are connection-local media IDs, never names or codes.
/// The video ID makes a delayed update harmless after a new publication.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScreenAudience {
    pub video: String,
    pub viewers: Vec<String>,
}

impl std::fmt::Debug for ScreenAudience {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ScreenAudience")
            .field("count", &self.viewers.len())
            .finish()
    }
}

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
    // Live text channels only. Goes up with every post, edit, deletion and
    // reaction here that this reader can see, but not when somebody else
    // blocks them. When a roster comes with another number than the page on
    // screen, read that page again. The number starts anywhere and belongs to
    // one connection. Older servers omit it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub activity: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema, TS)]
pub struct GroupMember {
    pub code: String,
    // The name this account shares with its groups, empty when it has none.
    // Servers without shared names omit it, and refuse SetProfile by closing
    // the socket. See `profile` for what a name can hold.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub name: Option<String>,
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

/// The last name known for a code that is listed without a member entry.
/// Codes without one are left out.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema, TS)]
pub struct SharedName {
    pub code: String,
    pub name: String,
}

/// What a linked device calls itself, such as "Pixel 9, Chrome". It follows
/// the rules of `profile`, and a device without a name is left out.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema, TS)]
#[serde(rename_all = "camelCase")]
pub struct DeviceName {
    pub public_key: String,
    pub name: String,
}

/// What became of the code that an account made last for one more device. It
/// never holds the code itself. Only the device that may make codes sees it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema, TS)]
#[serde(rename_all = "camelCase")]
pub struct DeviceLink {
    // The same as in DeviceLinkIssued.
    pub id: String,
    // The device that came in with the code, one of the linked ones. Omitted
    // while the code waits for one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub used_by: Option<String>,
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

/// Asks where an invitation leads, before there is an identity. It is the
/// body of `POST /api/v1/groups/invitation`, so no address holds the code.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema, TS)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct InvitationRequest {
    pub code: String,
}

/// What everybody with a code that works may know about the group. Any other
/// code gets a 404 with `ErrorCode::InvitationNotFound`. Servers from before
/// this request answer 404 with another error, and the code may still work.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema, TS)]
#[serde(rename_all = "camelCase")]
pub struct InvitationPreview {
    // The same as in GroupSnapshot, to find a group that somebody is in.
    pub id: String,
    // The name of the group and the number of people in it.
    pub group: String,
    pub members: u32,
    // Whether the group has no room for one more. If it is false and joining
    // still ends with `limitReached`, the person is in too many groups.
    pub full: bool,
    // The shared name of whoever made the invitation. Omitted without one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub from: Option<String>,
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
    // The peer's shared name, as in GroupMember. An archive keeps the name
    // the peer had when the conversation ended.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub name: Option<String>,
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
    // Absent when this server takes no voice messages and videos. Send none
    // then, because an older server does not know the request.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub media: Option<MediaLimits>,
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
    // The names banned people had when they were banned. Sent with `bans`
    // to people who can manage the group.
    #[serde(default, rename = "banNames", skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub ban_names: Option<Vec<SharedName>>,
    pub invites: Vec<GroupInvite>,
    // Only present when the server searches and passes on GIFs. The pass for
    // those requests. All members share it, and a restart changes it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub gifs: Option<String>,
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
    /// After Ready, the still comes first unless `poster` is zero, then the
    /// file. Each is cut into chunks of its own.
    UploadMedia {
        nonce: String,
        body: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        reply_to: Option<ReplyTarget>,
        kind: MediaKind,
        name: String,
        size: u32,
        milliseconds: u32,
        // Both or neither, and only for a video.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        width: Option<u16>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        height: Option<u16>,
        // Only for a voice message.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        waveform: Option<Vec<u8>>,
        // Bytes of the still, zero for none. Only for a video.
        poster: u32,
    },
    Fetch {
        message_id: String,
        // The small version of a picture, or the still of a video.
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
    /// The answer for a message with media. Its chunks follow. Access is
    /// checked on the way, and an Error takes the place of the next chunk
    /// when it has ended.
    Media {
        kind: MediaKind,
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

/// The five choices from before any emoji could be used. Each stands for one
/// emoji of the shared list.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema, TS)]
#[serde(rename_all = "camelCase")]
pub enum Reaction {
    Like,
    Love,
    Laugh,
    Celebrate,
    Surprised,
}

impl Reaction {
    pub const fn emoji(self) -> &'static str {
        match self {
            Self::Like => "\u{1f44d}",
            Self::Love => "\u{2764}\u{fe0f}",
            Self::Laugh => "\u{1f602}",
            Self::Celebrate => "\u{1f389}",
            Self::Surprised => "\u{1f62e}",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema, TS)]
pub struct ReactionCount {
    pub reaction: Reaction,
    pub count: u32,
    pub mine: bool,
}

/// One emoji under a message, with everybody who chose it, first come first.
/// Accounts, never devices. People this reader cannot see are left out.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema, TS)]
pub struct EmojiReaction {
    pub emoji: String,
    pub by: Vec<String>,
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
    // Never together with an attachment.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub media: Option<Media>,
    // Counts of the five old choices, for clients that know nothing else.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub reactions: Option<Vec<ReactionCount>>,
    // Every emoji under the message, the one with the oldest reaction first.
    // Taking that one back can move the emoji, so apps keep the places of
    // those on screen. Absent on servers that only know `reactions`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub emoji_reactions: Option<Vec<EmojiReaction>>,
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
    /// Set the name this account shows in all its groups and DMs. An empty
    /// name clears it. Older servers do not know this command and close the
    /// socket, so send it only after a snapshot with member names.
    SetProfile {
        name: String,
    },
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
    /// Add or take back one emoji of the shared list. Older servers do not
    /// know this command and close the socket, so send it only for a message
    /// that came with `emojiReactions`.
    React {
        group_id: String,
        channel_id: String,
        message_id: String,
        emoji: String,
        active: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        before: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        query: Option<String>,
    },
    /// For clients that only know the five old choices. Adding one takes back
    /// the account's other ones of the five. The revision is not compared.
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
    /// Ask for a code that links one more device. Whoever may link a device
    /// may do this, and a new code ends the last one. Older servers do not
    /// know this command or the next one and close the socket, so send them
    /// only after a response with `links`.
    IssueDeviceLink,
    /// Make the signing device one of the account that issued the code. It
    /// has no `actingFor`. The name is what the device calls itself. The
    /// server keeps the part of it that `profile::shareable` allows.
    ///
    /// Each refusal has one meaning. `invalidInvite`: the code does not work,
    /// or no longer. `invalid`: this very device issued it. `limitReached`: the
    /// account has as many devices as it may have. `forbidden`: this device
    /// had the account until a recovery replaced it, and needs a new identity
    /// before it can come back.
    RedeemDeviceLink {
        code: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        name: Option<String>,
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
    // The rest is only about voice messages and videos. Apps from before them
    // never ask for one and do not know these names.
    // As many as can be are on their way. It helps to try again soon. A
    // download begins like that of any file and says LimitReached for this then.
    Busy,
    // The sender has no space left until some of theirs expire or are deleted.
    AccountFull,
    // The same for everybody together. A server that takes none says it too.
    ServerFull,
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
        // The `activity` of the channel when this page was read.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        activity: Option<u32>,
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
        // The names blocked people had when they were blocked, for those the
        // caller could see then.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        names: Option<Vec<SharedName>>,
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
        // For those that have one. Older servers omit it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        names: Option<Vec<DeviceName>>,
        // Omitted when no code for one more device works, and by older servers.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        link: Option<DeviceLink>,
    },
    DeviceLinkIssued {
        // Finds this code in Devices.
        id: String,
        // Ten characters without a dash, as in `links::AppLink::Device`.
        code: String,
        // How long the code works from now on.
        seconds: u32,
    },
    DeviceLinked {
        // The account to act for from now on.
        #[serde(rename = "publicKey")]
        public_key: String,
        // The name its owner chose, for a device that has none yet.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        name: Option<String>,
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
    // Authenticated primary device permission. Older servers and pushes omit it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub can_create_group: Option<bool>,
    // True on servers that know links: the pages /join and /link, the preview
    // of an invitation and codes for devices. It is here and not in Devices,
    // because a device without a group may not list any but may redeem a code.
    // Older servers and pushes omit it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub links: Option<bool>,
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

impl std::fmt::Debug for InvitationRequest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("InvitationRequest { .. }")
    }
}

impl std::fmt::Debug for InvitationPreview {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("InvitationPreview { .. }")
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
    fn diagnostics_omit_shared_names() {
        let command = GroupCommand::SetProfile {
            name: "Mara".into(),
        };
        let response: GroupResponse = serde_json::from_value(named_snapshot()).unwrap();
        let blocks = GroupReply::Blocks {
            codes: vec!["clr-AAAA-AAAA".into()],
            names: Some(vec![SharedName {
                code: "clr-AAAA-AAAA".into(),
                name: "Mara".into(),
            }]),
        };
        let debug = format!("{command:?} {response:?} {blocks:?}");
        assert!(!debug.contains("Mara"), "{debug}");
    }

    #[test]
    fn diagnostics_omit_the_codes_of_links_and_where_they_lead() {
        let redeem = GroupCommand::RedeemDeviceLink {
            code: "secret".into(),
            name: Some("Mara's phone".into()),
        };
        let issued = GroupReply::DeviceLinkIssued {
            id: "0f1e".into(),
            code: "secret".into(),
            seconds: 600,
        };
        let linked = GroupReply::DeviceLinked {
            public_key: "private-account".into(),
            name: Some("Mara".into()),
        };
        let request = InvitationRequest {
            code: "secret".into(),
        };
        let preview = InvitationPreview {
            id: "private-group".into(),
            group: "Weekend crew".into(),
            members: 5,
            full: false,
            from: Some("Mara".into()),
        };
        let debug = format!("{redeem:?} {issued:?} {linked:?} {request:?} {preview:?}");
        for hidden in ["secret", "private-", "Mara", "Weekend crew"] {
            assert!(!debug.contains(hidden), "{debug}");
        }
    }

    fn named_snapshot() -> serde_json::Value {
        json!({"requestId":7, "result":{"type":"ok", "reply":{"type":"snapshot", "groups":[
            {"id":"g", "name":"Friends", "showPresence":false, "channels":[], "invites":[],
             "members":[{"code":"clr-AAAA-AAAA", "name":"Mara", "role":"owner", "blocked":false, "online":true}],
             "bans":["clr-BBBB-BBBB"], "banNames":[{"code":"clr-BBBB-BBBB", "name":"Zed"}]},
            {"id":"d", "name":"Direct messages", "showPresence":false, "channels":[], "invites":[],
             "members":[], "bans":[], "direct":{"peer":"clr-AAAA-AAAA", "name":"Mara", "state":"active"}}
        ]}}})
    }

    fn groups(response: serde_json::Value) -> Vec<GroupSnapshot> {
        let response: GroupResponse = serde_json::from_value(response).unwrap();
        let GroupResult::Ok {
            reply: GroupReply::Snapshot { groups },
        } = response.result
        else {
            panic!("expected a snapshot")
        };
        groups
    }

    #[test]
    fn shared_names_are_additive_and_absent_on_older_servers() {
        let new = named_snapshot();
        let parsed: GroupResponse = serde_json::from_value(new.clone()).unwrap();
        assert_eq!(serde_json::to_value(parsed).unwrap(), new);
        let named = groups(new.clone());
        assert_eq!(named[0].members[0].name.as_deref(), Some("Mara"));
        assert_eq!(named[0].ban_names.as_ref().unwrap()[0].name, "Zed");
        assert_eq!(
            named[1].direct.as_ref().unwrap().name.as_deref(),
            Some("Mara")
        );
        let mut old = new;
        let list = &mut old["result"]["reply"]["groups"];
        list[0]["members"][0]
            .as_object_mut()
            .unwrap()
            .remove("name");
        list[0].as_object_mut().unwrap().remove("banNames");
        list[1]["direct"].as_object_mut().unwrap().remove("name");
        let plain = groups(old.clone());
        assert_eq!(plain[0].members[0].name, None);
        assert_eq!(plain[0].ban_names, None);
        assert_eq!(plain[1].direct.as_ref().unwrap().name, None);
        let parsed: GroupResponse = serde_json::from_value(old.clone()).unwrap();
        assert_eq!(serde_json::to_value(parsed).unwrap(), old);
    }

    #[test]
    fn the_gif_pass_is_additive_and_absent_on_other_servers() {
        let without = named_snapshot();
        assert!(groups(without.clone()).iter().all(|g| g.gifs.is_none()));
        let mut with = without;
        with["result"]["reply"]["groups"][1]["gifs"] = json!("pass");
        assert_eq!(groups(with.clone())[1].gifs.as_deref(), Some("pass"));
        let parsed: GroupResponse = serde_json::from_value(with.clone()).unwrap();
        assert_eq!(serde_json::to_value(parsed).unwrap(), with);
    }

    // Installed clients read a new server's names the way these types read a
    // field nobody has added yet. A strict response type would end the session.
    #[test]
    fn installed_clients_ignore_response_fields_added_later() {
        fn add_unknown(value: &mut serde_json::Value) {
            match value {
                serde_json::Value::Object(fields) => {
                    fields.values_mut().for_each(add_unknown);
                    fields.insert("addedLater".into(), json!({"any": ["thing"]}));
                }
                serde_json::Value::Array(items) => items.iter_mut().for_each(add_unknown),
                _ => {}
            }
        }
        let known = named_snapshot();
        let mut newer = known.clone();
        add_unknown(&mut newer);
        assert_eq!(
            newer["result"]["reply"]["groups"][0]["members"][0]["addedLater"]["any"][0],
            "thing"
        );
        assert_eq!(groups(newer), groups(known));
        for known in [
            json!({"type":"blocks", "codes":["clr-AAAA-AAAA"]}),
            json!({"type":"devices", "publicKeys":["a", "b"], "names":[{"publicKey":"b", "name":"Phone"}], "link":{"id":"0f1e"}}),
        ] {
            let mut newer = known.clone();
            add_unknown(&mut newer);
            assert_eq!(
                serde_json::from_value::<GroupReply>(newer).unwrap(),
                serde_json::from_value::<GroupReply>(known).unwrap()
            );
        }
    }

    #[test]
    fn device_names_and_links_are_absent_on_older_servers() {
        let new = json!({"links":true, "requestId":4, "result":{"type":"ok", "reply":{
            "type":"devices", "publicKeys":["a", "b"], "names":[{"publicKey":"b", "name":"Phone"}],
            "link":{"id":"0f1e", "usedBy":"b"}
        }}});
        let mut old = new.clone();
        old.as_object_mut().unwrap().remove("links");
        for field in ["names", "link"] {
            let reply = old["result"]["reply"].as_object_mut().unwrap();
            reply.remove(field).unwrap();
        }
        let public_keys = vec!["a".into(), "b".into()];
        let named = GroupReply::Devices {
            public_keys: public_keys.clone(),
            names: Some(vec![DeviceName {
                public_key: "b".into(),
                name: "Phone".into(),
            }]),
            link: Some(DeviceLink {
                id: "0f1e".into(),
                used_by: Some("b".into()),
            }),
        };
        let bare = GroupReply::Devices {
            public_keys,
            names: None,
            link: None,
        };
        for (response, links, reply) in [(new, Some(true), named), (old, None, bare)] {
            let parsed: GroupResponse = serde_json::from_value(response.clone()).unwrap();
            assert_eq!(serde_json::to_value(&parsed).unwrap(), response);
            assert_eq!(parsed.links, links);
            assert_eq!(parsed.result, GroupResult::Ok { reply });
        }
    }

    #[test]
    fn a_device_link_is_issued_and_redeemed_in_camel_case() {
        for command in [
            json!({"type":"issueDeviceLink"}),
            json!({"type":"redeemDeviceLink", "code":"K7QM4RTX9P"}),
            json!({"type":"redeemDeviceLink", "code":"K7QM4RTX9P", "name":"Pixel 9, Chrome"}),
        ] {
            let decoded: GroupCommand = serde_json::from_value(command.clone()).unwrap();
            assert_eq!(serde_json::to_value(decoded).unwrap(), command);
        }
        for reply in [
            json!({"type":"deviceLinkIssued", "id":"0f1e", "code":"K7QM4RTX9P", "seconds":600}),
            json!({"type":"devices", "publicKeys":[], "link":{"id":"0f1e"}}),
            json!({"type":"deviceLinked", "publicKey":"a"}),
            json!({"type":"deviceLinked", "publicKey":"a", "name":"Mara"}),
        ] {
            let decoded: GroupReply = serde_json::from_value(reply.clone()).unwrap();
            assert_eq!(serde_json::to_value(decoded).unwrap(), reply);
        }
    }

    #[test]
    fn an_invitation_is_previewed_with_or_without_a_name() {
        for preview in [
            json!({"id":"0f1e", "group":"Weekend crew", "members":5, "full":false}),
            json!({"id":"0f1e", "group":"Weekend crew", "members":32, "full":true, "from":"Mara"}),
        ] {
            let decoded: InvitationPreview = serde_json::from_value(preview.clone()).unwrap();
            assert_eq!(serde_json::to_value(decoded).unwrap(), preview);
        }
        let mut request = json!({"code":"0f1e"});
        let decoded: InvitationRequest = serde_json::from_value(request.clone()).unwrap();
        assert_eq!(serde_json::to_value(decoded).unwrap(), request);
        request["actor"] = json!("clr-AAAA-AAAA");
        assert!(serde_json::from_value::<InvitationRequest>(request).is_err());
    }

    // An older server says 404 as well, with `invalid_message`, because it
    // does not know the request. The invitation may still work there.
    #[test]
    fn a_refused_invitation_has_an_error_of_its_own() {
        let refused = json!(crate::ErrorCode::InvitationNotFound);
        assert_eq!(refused, "invitation_not_found");
    }

    // This is why clients wait for a member name before they send one, and
    // for `links` before they ask for a device link.
    #[test]
    fn a_server_refuses_to_parse_commands_it_does_not_know() {
        let request = json!({"requestId":3, "command":{"type":"setProfile", "name":"Mara"}});
        let decoded: GroupRequest = serde_json::from_value(request.clone()).unwrap();
        assert_eq!(serde_json::to_value(decoded).unwrap(), request);
        let later = json!({"requestId":3, "command":{"type":"addedLater", "name":"Mara"}});
        assert!(serde_json::from_value::<GroupRequest>(later).is_err());
    }

    #[test]
    fn a_reaction_names_its_emoji_and_the_five_old_choices_have_one() {
        let request = json!({"requestId":3, "command":{"type":"react", "groupId":"g",
            "channelId":"c", "messageId":"m", "emoji":"\u{1f98a}", "active":true, "query":"fox"}});
        let decoded: GroupRequest = serde_json::from_value(request.clone()).unwrap();
        assert_eq!(serde_json::to_value(decoded).unwrap(), request);
        for (choice, name) in [
            (Reaction::Like, "thumbs up"),
            (Reaction::Love, "red heart"),
            (Reaction::Laugh, "face with tears of joy"),
            (Reaction::Celebrate, "party popper"),
            (Reaction::Surprised, "face with open mouth"),
        ] {
            assert_eq!(crate::emoji::find(choice.emoji()).unwrap().name, name);
        }
    }

    #[test]
    fn rejected_invites_correlate_without_echoing_the_token() {
        let error = GroupResponse {
            can_create_group: None,
            links: None,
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
