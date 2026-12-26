//! Installed clients read a newer server with the types they were built with.
use clarity_protocol::{
    ChannelKind, ChannelMessage, EmojiReaction, GroupChannel, GroupCommand, GroupMember,
    GroupReply, GroupRequest, GroupResponse, GroupResult, GroupRole, GroupSnapshot, Reaction,
    ReactionCount,
};
use serde_json::{Value, json};

/// The types that pages and snapshots had before any emoji could be used.
/// They stay as they are, because those clients do too.
mod installed {
    use serde::{Deserialize, Serialize};

    #[derive(Deserialize, Serialize)]
    #[serde(rename_all = "camelCase")]
    pub enum GroupRole {
        Owner,
        Moderator,
        Member,
    }

    #[derive(Deserialize, Serialize)]
    #[serde(rename_all = "camelCase")]
    pub enum NotificationMode {
        All,
        Mentions,
        Muted,
    }

    #[derive(Deserialize, Serialize)]
    #[serde(rename_all = "camelCase")]
    pub enum ChannelKind {
        Text,
        Voice,
    }

    #[derive(Deserialize, Serialize)]
    pub struct GroupChannel {
        pub id: String,
        pub name: String,
        pub kind: ChannelKind,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub unread: Option<u32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub mentions: Option<u32>,
        #[serde(
            default,
            rename = "notificationMode",
            skip_serializing_if = "Option::is_none"
        )]
        pub notification_mode: Option<NotificationMode>,
        #[serde(
            default,
            rename = "alertRevision",
            skip_serializing_if = "Option::is_none"
        )]
        pub alert_revision: Option<u32>,
    }

    #[derive(Deserialize, Serialize)]
    pub struct GroupMember {
        pub code: String,
        pub role: GroupRole,
        #[serde(default)]
        pub blocked: bool,
        #[serde(default)]
        pub online: bool,
        #[serde(
            default,
            rename = "voiceChannelId",
            skip_serializing_if = "Option::is_none"
        )]
        pub voice_channel_id: Option<String>,
    }

    #[derive(Deserialize, Serialize)]
    #[serde(rename_all = "camelCase")]
    pub struct GroupInvite {
        pub id: String,
        pub expires_at: u64,
    }

    #[derive(Deserialize, Serialize)]
    #[serde(rename_all = "camelCase")]
    pub enum DirectState {
        Incoming,
        Outgoing,
        Active,
        Archived,
    }

    #[derive(Deserialize, Serialize)]
    pub struct DirectConversation {
        pub peer: String,
        pub state: DirectState,
        #[serde(default, rename = "endedAt", skip_serializing_if = "Option::is_none")]
        pub ended_at: Option<u64>,
    }

    #[derive(Deserialize, Serialize)]
    pub struct GroupSnapshot {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub direct: Option<DirectConversation>,
        #[serde(
            default,
            rename = "voiceEnabled",
            skip_serializing_if = "Option::is_none"
        )]
        pub voice_enabled: Option<bool>,
        #[serde(default, rename = "showPresence")]
        pub show_presence: bool,
        #[serde(default, rename = "showVoice", skip_serializing_if = "Option::is_none")]
        pub show_voice: Option<bool>,
        pub id: String,
        pub name: String,
        pub channels: Vec<GroupChannel>,
        pub members: Vec<GroupMember>,
        pub bans: Vec<String>,
        pub invites: Vec<GroupInvite>,
    }

    #[derive(Deserialize, Serialize)]
    #[serde(rename_all = "camelCase")]
    pub enum FileKind {
        Png,
        Jpeg,
        Text,
    }

    #[derive(Deserialize, Serialize)]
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
            expires_at: u64,
        },
        Expired,
    }

    #[derive(Deserialize, Serialize)]
    #[serde(rename_all = "camelCase")]
    pub enum Reaction {
        Like,
        Love,
        Laugh,
        Celebrate,
        Surprised,
    }

    #[derive(Deserialize, Serialize)]
    pub struct ReactionCount {
        pub reaction: Reaction,
        pub count: u32,
        pub mine: bool,
    }

    #[derive(Deserialize, Serialize)]
    #[serde(tag = "kind", rename_all = "camelCase")]
    pub enum ReplyPreview {
        Visible { author: String, excerpt: String },
        Unavailable,
    }

    #[derive(Deserialize, Serialize)]
    #[serde(rename_all = "camelCase")]
    pub struct ChannelMessage {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub attachment: Option<Attachment>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub reactions: Option<Vec<ReactionCount>>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub reply: Option<ReplyPreview>,
        pub id: String,
        pub author: String,
        pub body: String,
        pub sent_at: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub unread: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub mentioned: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub revision: Option<u32>,
    }

    #[derive(Deserialize, Serialize)]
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
            ack: Option<String>,
        },
        Snapshot {
            groups: Vec<GroupSnapshot>,
        },
    }

    #[derive(Deserialize, Serialize)]
    #[serde(tag = "type", rename_all = "camelCase")]
    pub enum GroupResult {
        Ok { reply: GroupReply },
    }

    #[derive(Deserialize, Serialize)]
    #[serde(rename_all = "camelCase")]
    pub struct GroupResponse {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub can_create_group: Option<bool>,
        pub request_id: u32,
        pub result: GroupResult,
    }
}

fn respond(reply: GroupReply) -> GroupResponse {
    GroupResponse {
        can_create_group: Some(false),
        links: None,
        request_id: 7,
        result: GroupResult::Ok { reply },
    }
}

/// What an installed client understands of a response, written down again.
fn understood(response: &GroupResponse) -> Value {
    let sent = serde_json::to_string(response).unwrap();
    let read: installed::GroupResponse = serde_json::from_str(&sent).unwrap();
    serde_json::to_value(read).unwrap()
}

#[test]
fn a_page_with_any_emoji_reads_like_one_from_before() {
    let page = |emoji_reactions, activity| {
        respond(GroupReply::Messages {
            group_id: "g".into(),
            channel_id: "c".into(),
            messages: vec![ChannelMessage {
                media: None,
                attachment: None,
                reactions: Some(vec![ReactionCount {
                    reaction: Reaction::Like,
                    count: 2,
                    mine: true,
                }]),
                emoji_reactions,
                reply: None,
                id: "m".into(),
                author: "clr-AAAA-AAAA".into(),
                body: "hello".into(),
                sent_at: 1,
                unread: None,
                mentioned: None,
                revision: Some(3),
            }],
            has_older: false,
            activity,
            ack: None,
        })
    };
    let one = |emoji: &str, by: &[&str]| EmojiReaction {
        emoji: emoji.into(),
        by: by.iter().map(|code| (*code).to_owned()).collect(),
    };
    let reactions = vec![
        one("\u{1f98a}", &["clr-BBBB-BBBB"]),
        one("\u{1f44d}", &["clr-AAAA-AAAA", "clr-BBBB-BBBB"]),
    ];
    let mut new = page(Some(reactions), Some(9));
    new.links = Some(true);
    let sent = &serde_json::to_value(&new).unwrap()["result"]["reply"];
    assert_eq!(sent["activity"], 9);
    assert_eq!(
        sent["messages"][0]["emojiReactions"][0],
        json!({"emoji": "\u{1f98a}", "by": ["clr-BBBB-BBBB"]})
    );
    let before = serde_json::to_value(page(None, None)).unwrap();
    assert_eq!(understood(&new), before);
}

#[test]
fn a_snapshot_with_channel_activity_and_gifs_reads_like_one_from_before() {
    let snapshot = |activity, name, gifs| {
        respond(GroupReply::Snapshot {
            groups: vec![GroupSnapshot {
                media: None,
                direct: None,
                voice_enabled: None,
                show_presence: false,
                show_voice: None,
                id: "g".into(),
                name: "Friends".into(),
                channels: vec![GroupChannel {
                    id: "c".into(),
                    name: "general".into(),
                    kind: ChannelKind::Text,
                    unread: Some(4),
                    mentions: Some(0),
                    notification_mode: None,
                    alert_revision: Some(1),
                    activity,
                }],
                members: vec![GroupMember {
                    code: "clr-AAAA-AAAA".into(),
                    name,
                    role: GroupRole::Owner,
                    blocked: false,
                    online: true,
                    voice_channel_id: None,
                }],
                bans: vec![],
                ban_names: None,
                invites: vec![],
                gifs,
            }],
        })
    };
    let mut new = snapshot(Some(9), Some("Mara".into()), Some("pass".into()));
    new.links = Some(true);
    let sent = serde_json::to_value(&new).unwrap();
    assert_eq!(
        sent["result"]["reply"]["groups"][0]["channels"][0]["activity"],
        9
    );
    assert_eq!(sent["result"]["reply"]["groups"][0]["gifs"], "pass");
    assert_eq!(
        understood(&new),
        serde_json::to_value(snapshot(None, None, None)).unwrap()
    );
}

#[test]
fn the_server_still_reads_the_reaction_of_an_installed_client() {
    let request = json!({"requestId": 3, "command": {
        "type": "setReaction", "groupId": "g", "channelId": "c", "messageId": "m",
        "revision": 2, "reaction": "love", "active": true, "before": "b"
    }});
    let read: GroupRequest = serde_json::from_value(request.clone()).unwrap();
    assert!(matches!(
        read.command,
        GroupCommand::SetReaction {
            reaction: Reaction::Love,
            active: true,
            ..
        }
    ));
    assert_eq!(serde_json::to_value(read).unwrap(), request);
}
