//! The client presence session against a real server: two identities that add
//! each other end up seeing each other online.

use std::collections::HashSet;
use std::net::SocketAddr;
use std::sync::Arc;

use clarity_client::presence::{PresenceConfig, PresenceEvent, PresenceSession, PresenceState};
use clarity_core::{RoomActorConfig, TurnConfig};
use clarity_identity::Identity;
use clarity_protocol::{
    ErrorCode, FriendPresence, PROTOCOL_VERSION, PresenceClientMessage, PresenceServerMessage,
};
use clarity_server::{AppConfig, AppState, build_router, config::Environment};
use futures_util::{SinkExt, StreamExt};
use secrecy::SecretString;
use time::Duration;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc::UnboundedReceiver;
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::Message;
use url::Url;

struct TestServer {
    http_base: String,
    task: tokio::task::JoinHandle<()>,
}

impl Drop for TestServer {
    fn drop(&mut self) {
        self.task.abort();
    }
}

async fn spawn_server() -> TestServer {
    spawn_with_creator(None).await
}

async fn spawn_with_creator(creator: Option<[u8; 32]>) -> TestServer {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let address = listener.local_addr().expect("addr");
    let state = AppState::new(test_config(address));
    let state = match creator {
        None => state,
        Some(key) => state.with_groups(":memory:".as_ref(), key).expect("groups"),
    };
    let app = build_router(state).into_make_service_with_connect_info::<SocketAddr>();
    let task = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    TestServer {
        http_base: format!("http://{address}"),
        task,
    }
}

/// The groups in a reply, without the numbers that belong to one connection.
fn unnumbered(reply: clarity_protocol::GroupReply) -> Vec<clarity_protocol::GroupSnapshot> {
    let clarity_protocol::GroupReply::Snapshot { mut groups } = reply else {
        panic!()
    };
    for channel in groups.iter_mut().flat_map(|group| &mut group.channels) {
        channel.activity = None;
    }
    groups
}

#[tokio::test]
async fn native_groups_prove_identity_and_redeem_a_single_use_invitation() {
    use clarity_client::presence::group_command;
    use clarity_protocol::{GroupCommand, GroupError, GroupReply};
    let owner = Identity::create("Owner", "desktop").unwrap();
    let guest = Identity::create("Guest", "desktop").unwrap();
    let server = spawn_with_creator(Some(owner.public_key())).await;
    let config = |identity: &Identity| {
        let mut config = presence_config(&server, identity);
        config.url = config.url.replace("/presence", "/groups");
        config
    };
    for (identity, allowed) in [(&owner, true), (&guest, false)] {
        let session = clarity_client::presence::GroupSession::start(
            &tokio::runtime::Handle::current(),
            config(identity),
            None,
            || {},
        );
        assert!(!session.show_create_group() && !session.links());
        let (tx, rx) = tokio::sync::oneshot::channel();
        session.submit(GroupCommand::List, tx).unwrap();
        assert!(
            matches!(tokio::time::timeout(TIMEOUT,rx).await.unwrap().unwrap(),Ok(GroupReply::Snapshot{groups}) if groups.is_empty())
        );
        assert_eq!(session.show_create_group(), allowed);
        assert!(session.links());
    }
    let create = GroupCommand::Create {
        name: "Friends".into(),
    };
    assert_eq!(
        group_command(config(&guest), create.clone()).await,
        Err(GroupError::Forbidden)
    );
    let GroupReply::Snapshot { groups } = group_command(config(&owner), create).await.unwrap()
    else {
        panic!()
    };
    let group_id = groups[0].id.clone();
    let GroupReply::InviteCreated { token, .. } = group_command(
        config(&owner),
        GroupCommand::CreateInvite {
            group_id: group_id.clone(),
            ttl_seconds: 3600,
        },
    )
    .await
    .unwrap() else {
        panic!()
    };
    let join = GroupCommand::Redeem { token };
    let GroupReply::Snapshot { mut groups } =
        group_command(config(&guest), join.clone()).await.unwrap()
    else {
        panic!()
    };
    assert_eq!(groups[0].id, group_id);
    assert_eq!(groups[0].members.len(), 2);
    assert_eq!(groups[0].channels.len(), 2);
    assert_eq!(
        group_command(config(&guest), join).await,
        Err(GroupError::InvalidInvite)
    );

    use clarity_client::presence::{group_command_as, group_creator_key, group_public_key};
    let device = Identity::create("Owner", "second device").unwrap();
    let primary = Some(owner.public_key());
    let public_key = group_creator_key(device.public_key());
    assert_eq!(group_public_key(&public_key), Some(device.public_key()));
    assert_eq!(group_public_key(&owner.friend_code()), None);
    let list = || group_command_as(config(&device), primary, GroupCommand::List);
    assert_eq!(list().await, Err(GroupError::Forbidden));
    let devices = group_command(
        config(&owner),
        GroupCommand::LinkDevice {
            public_key: public_key.clone(),
        },
    )
    .await
    .unwrap();
    assert_eq!(
        devices,
        GroupReply::Devices {
            public_keys: vec![public_key.clone()],
            names: Some(vec![]),
            link: None,
        }
    );
    // The owner sees the same group, with the ban list of a manager.
    assert_eq!(groups[0].ban_names.replace(vec![]), None);
    let seen = GroupReply::Snapshot { groups };
    assert_eq!(unnumbered(list().await.unwrap()), unnumbered(seen));
    let target = guest.friend_code();
    let shared = clarity_protocol::SharedName {
        code: target.clone(),
        name: "Mara".into(),
    };
    let named = |name: &str| {
        let command = GroupCommand::SetProfile { name: name.into() };
        group_command(config(&guest), command)
    };
    assert!(matches!(
        named(" Mara ").await,
        Ok(GroupReply::Snapshot { .. })
    ));
    assert_eq!(named("a\u{202e}b").await, Err(GroupError::Invalid));
    let blocked = GroupReply::Blocks {
        codes: vec![target.clone()],
        names: Some(vec![shared]),
    };
    assert_eq!(
        group_command_as(
            config(&device),
            primary,
            GroupCommand::Block {
                code: target.clone()
            }
        )
        .await,
        Ok(blocked.clone())
    );
    assert_eq!(
        group_command(config(&owner), GroupCommand::ListBlocks).await,
        Ok(blocked)
    );
    assert_eq!(
        group_command(config(&owner), GroupCommand::Unblock { code: target }).await,
        Ok(GroupReply::Blocks {
            codes: vec![],
            names: Some(vec![])
        })
    );
    assert_eq!(
        group_command_as(config(&device), primary, GroupCommand::ListDevices).await,
        Err(GroupError::Forbidden)
    );
    assert_eq!(
        group_command(config(&device), GroupCommand::List).await,
        Ok(GroupReply::Snapshot { groups: vec![] })
    );
    let wake = std::sync::Arc::new(tokio::sync::Notify::new());
    let signal = wake.clone();
    let mut session = clarity_client::presence::GroupSession::start(
        &tokio::runtime::Handle::current(),
        config(&device),
        primary,
        move || signal.notify_one(),
    );
    let (tx, rx) = tokio::sync::oneshot::channel();
    session.submit(GroupCommand::List, tx).unwrap();
    let first = tokio::time::timeout(TIMEOUT, rx).await.unwrap().unwrap();
    assert!(matches!(first, Ok(GroupReply::Snapshot { groups }) if groups.len()==1));
    group_command(
        config(&owner),
        GroupCommand::Block {
            code: guest.friend_code(),
        },
    )
    .await
    .unwrap();
    let updated = tokio::time::timeout(TIMEOUT, async {
        loop {
            wake.notified().await;
            if let Some(groups) = session.take_roster() {
                break groups;
            }
        }
    })
    .await
    .unwrap();
    assert!(
        updated[0]
            .members
            .iter()
            .any(|member| member.code == guest.friend_code() && member.blocked)
    );
    named("Mara Q").await.unwrap();
    let renamed = tokio::time::timeout(TIMEOUT, async {
        loop {
            wake.notified().await;
            if let Some(groups) = session.take_roster() {
                break groups;
            }
        }
    })
    .await
    .unwrap();
    let member = renamed[0]
        .members
        .iter()
        .find(|member| member.code == guest.friend_code());
    assert_eq!(member.unwrap().name.as_deref(), Some("Mara Q"));
    group_command(config(&owner), GroupCommand::RevokeDevice { public_key })
        .await
        .unwrap();
    assert_eq!(
        tokio::time::timeout(TIMEOUT, session.closed())
            .await
            .unwrap(),
        GroupError::Forbidden
    );
    assert_eq!(list().await, Err(GroupError::Forbidden));
}

#[tokio::test]
async fn linked_refresh_reads_edits_and_deletion_at_zero_unread_until_revocation() {
    use clarity_client::presence::{
        GroupSession, group_command, group_command_as, group_creator_key,
    };
    use clarity_protocol::{ChannelKind, GroupCommand as Cmd, GroupError, GroupReply};
    let owner = Identity::create("Owner", "primary").unwrap();
    let device = Identity::create("Owner", "linked").unwrap();
    let server = spawn_with_creator(Some(owner.public_key())).await;
    let config = |identity: &Identity| {
        let mut config = presence_config(&server, identity);
        config.url = config.url.replace("/presence", "/groups");
        config
    };
    let send = |command| group_command(config(&owner), command);
    let GroupReply::Snapshot { groups } = send(Cmd::Create {
        name: "Friends".into(),
    })
    .await
    .unwrap() else {
        panic!()
    };
    let group_id = groups[0].id.clone();
    let channel_id = groups[0]
        .channels
        .iter()
        .find(|c| c.kind == ChannelKind::Text)
        .unwrap()
        .id
        .clone();
    let public_key = group_creator_key(device.public_key());
    send(Cmd::LinkDevice {
        public_key: public_key.clone(),
    })
    .await
    .unwrap();
    let primary = Some(owner.public_key());
    let session = GroupSession::start(
        &tokio::runtime::Handle::current(),
        config(&device),
        primary,
        || {},
    );
    let read = async |command| {
        let (tx, rx) = tokio::sync::oneshot::channel();
        session.submit(command, tx).unwrap();
        tokio::time::timeout(TIMEOUT, rx)
            .await
            .unwrap()
            .unwrap()
            .unwrap()
    };
    let history = || Cmd::History {
        group_id: group_id.clone(),
        channel_id: channel_id.clone(),
        before: None,
    };
    let refresh = async || {
        let GroupReply::Snapshot { groups } = read(Cmd::List).await else {
            panic!()
        };
        assert!(!session.show_create_group());
        assert!(
            groups[0]
                .channels
                .iter()
                .any(|c| c.id == channel_id && c.unread == Some(0))
        );
        let GroupReply::Messages { messages, .. } = read(history()).await else {
            panic!()
        };
        messages
    };
    send(Cmd::PostMessage {
        group_id: group_id.clone(),
        channel_id: channel_id.clone(),
        body: "original".into(),
        nonce: uuid::Uuid::new_v4().to_string(),
        reply_to: None,
    })
    .await
    .unwrap();
    let original = refresh().await;
    assert_eq!(original[0].body, "original");
    let message_id = original[0].id.clone();
    send(Cmd::EditMessage {
        group_id: group_id.clone(),
        channel_id: channel_id.clone(),
        message_id: message_id.clone(),
        revision: original[0].revision.unwrap(),
        body: "updated".into(),
    })
    .await
    .unwrap();
    let updated = refresh().await;
    assert_eq!(updated[0].id, message_id);
    assert_eq!(updated[0].body, "updated");
    send(Cmd::DeleteMessage {
        group_id: group_id.clone(),
        channel_id: channel_id.clone(),
        message_id,
        revision: updated[0].revision.unwrap(),
    })
    .await
    .unwrap();
    assert!(refresh().await.is_empty());
    send(Cmd::RevokeDevice { public_key }).await.unwrap();
    assert_eq!(
        tokio::time::timeout(TIMEOUT, session.closed())
            .await
            .unwrap(),
        GroupError::Forbidden
    );
    assert_eq!(
        group_command_as(config(&device), primary, history()).await,
        Err(GroupError::Forbidden)
    );
}

#[tokio::test]
async fn a_file_takes_the_longest_text_along_and_a_retry_shares_it_only_once() {
    use clarity_client::presence::{FileClient, group_command};
    use clarity_protocol::{ChannelKind, GroupCommand, GroupReply};
    let owner = Identity::create("Owner", "desktop").unwrap();
    let server = spawn_with_creator(Some(owner.public_key())).await;
    let mut config = presence_config(&server, &owner);
    config.url = config.url.replace("/presence", "/groups");
    let create = GroupCommand::Create {
        name: "Friends".into(),
    };
    let GroupReply::Snapshot { groups } = group_command(config.clone(), create).await.unwrap()
    else {
        panic!()
    };
    let mut channels = groups[0].channels.iter();
    let channel = channels.find(|c| c.kind == ChannelKind::Text).unwrap();
    let client = FileClient {
        config: config.clone(),
        primary: None,
        group_id: groups[0].id.clone(),
        channel_id: channel.id.clone(),
    };
    // As much as a message can have, and each byte of it takes two in the request.
    let body = "\"\n\"".repeat(1024);
    let bytes = vec![b'n'; 8193];
    let nonce = uuid::Uuid::new_v4().to_string();
    for _ in 0..2 {
        let sent = client
            .upload("list.txt", &bytes, &body, &nonce, &|_| ())
            .await;
        assert_eq!(sent, Ok(()));
    }
    let history = GroupCommand::History {
        group_id: client.group_id.clone(),
        channel_id: client.channel_id.clone(),
        before: None,
    };
    let GroupReply::Messages { messages, .. } = group_command(config, history).await.unwrap()
    else {
        panic!()
    };
    let [message] = messages.as_slice() else {
        panic!("{} messages", messages.len())
    };
    assert_eq!(message.body, body);
    let file = message.attachment.as_ref().unwrap();
    let got = client.fetch(&message.id, file, false, &|_| ()).await;
    assert_eq!(got, Ok(bytes));
}

#[tokio::test]
async fn a_voice_message_answers_another_and_says_how_far_it_is() {
    use clarity_client::presence::{FileClient, MediaFile, group_command};
    use clarity_protocol::{
        ChannelKind, ChannelMessage, GroupCommand, GroupError, GroupReply, Media, MediaKind,
        ReplyPreview, ReplyTarget,
    };
    use std::sync::{Arc, Mutex};
    let owner = Identity::create("Owner", "desktop").unwrap();
    let server = spawn_with_creator(Some(owner.public_key())).await;
    let mut config = presence_config(&server, &owner);
    config.url = config.url.replace("/presence", "/groups");
    let create = GroupCommand::Create {
        name: "Friends".into(),
    };
    let GroupReply::Snapshot { groups } = group_command(config.clone(), create).await.unwrap()
    else {
        panic!()
    };
    let mut channels = groups[0].channels.iter();
    let channel = channels.find(|c| c.kind == ChannelKind::Text).unwrap();
    let client = FileClient {
        config: config.clone(),
        primary: None,
        group_id: groups[0].id.clone(),
        channel_id: channel.id.clone(),
    };
    let history = async || -> Vec<ChannelMessage> {
        let command = GroupCommand::History {
            group_id: client.group_id.clone(),
            channel_id: client.channel_id.clone(),
            before: None,
        };
        match group_command(config.clone(), command).await {
            Ok(GroupReply::Messages { messages, .. }) => messages,
            _ => panic!("no history"),
        }
    };
    let steps = Mutex::new(vec![]);
    let moved = |bytes| steps.lock().unwrap().push(bytes);
    let [first, sent, late, wrong] = [(); 4].map(|()| uuid::Uuid::new_v4().to_string());
    let hello = client.upload("hello.txt", b"hello", "hello", &first, &moved);
    assert_eq!(hello.await, Ok(()));
    let asked = history().await.remove(0);
    let target = |revision| ReplyTarget {
        id: asked.id.clone(),
        revision,
    };
    let mut bytes = vec![7; 9000];
    bytes[..4].copy_from_slice(b"\x1a\x45\xdf\xa3");
    let mut file = MediaFile {
        kind: MediaKind::Voice,
        name: "Voice message.webm".into(),
        bytes: Arc::new(bytes),
        milliseconds: 12_000,
        sides: None,
        waveform: Some(vec![0, 31]),
        still: None,
    };
    let words = "Voice message (0:12)";
    // The second one is a try after an answer that got lost.
    for _ in 0..2 {
        steps.lock().unwrap().clear();
        let answers = Some(target(asked.revision.unwrap()));
        let done = client.upload_media(&file, words, answers, &sent, &moved);
        assert_eq!(done.await, Ok(()));
        assert_eq!(*steps.lock().unwrap(), [4096, 8192, 9000]);
    }
    let messages = history().await;
    assert_eq!(messages.len(), 2);
    let message = &messages[1];
    assert_eq!(message.body, words);
    assert!(matches!(&message.reply,
        Some(ReplyPreview::Visible { excerpt, .. }) if excerpt == "hello"));
    let media = message.media.as_ref().unwrap();
    assert!(matches!(media, Media::Available { waveform: Some(bars), .. } if *bars == [0, 31]));
    steps.lock().unwrap().clear();
    let got = client.fetch_media(&message.id, media, false, &moved).await;
    assert_eq!(got.as_ref(), Ok(&*file.bytes));
    assert_eq!(*steps.lock().unwrap(), [4096, 8192, 9000]);
    let gone = Some(target(asked.revision.unwrap() + 1));
    let late = client.upload_media(&file, words, gone, &late, &moved);
    assert_eq!(late.await, Err(GroupError::NotFound));
    // The server refuses it at its first bytes, long before it has all of them.
    file.bytes = Arc::new(vec![7; 8 << 20]);
    steps.lock().unwrap().clear();
    let wrong = client.upload_media(&file, words, None, &wrong, &moved);
    assert_eq!(wrong.await, Err(GroupError::Invalid));
    assert!(
        steps
            .lock()
            .unwrap()
            .last()
            .is_some_and(|last| *last < 8 << 20)
    );
    assert_eq!(history().await.len(), 2);
}

#[tokio::test]
async fn recovered_native_controller_can_reopen_the_account_without_replaying_the_secret() {
    use clarity_client::presence::{
        group_command, group_command_as, group_creator_key, group_public_key,
    };
    use clarity_protocol::{GroupCommand, GroupReply};
    let original = Identity::create("Owner", "original").unwrap();
    let replacement = Identity::create("Owner", "replacement").unwrap();
    let server = spawn_with_creator(Some(original.public_key())).await;
    let config = |identity: &Identity| {
        let mut config = presence_config(&server, identity);
        config.url = config.url.replace("/presence", "/groups");
        config
    };
    let before = group_command(
        config(&original),
        GroupCommand::Create {
            name: "Game night".into(),
        },
    )
    .await
    .unwrap();
    let saved_key = group_creator_key(original.public_key());
    let GroupReply::RecoveryIssued { token } =
        group_command(config(&original), GroupCommand::IssueRecovery)
            .await
            .unwrap()
    else {
        panic!()
    };
    let recover = GroupCommand::Recover { token };
    let GroupReply::Recovered { public_key } = group_command(config(&replacement), recover.clone())
        .await
        .unwrap()
    else {
        panic!()
    };
    assert_eq!(public_key, saved_key);
    assert!(group_command(config(&original), recover).await.is_err());
    let account = group_public_key(&saved_key);
    let after = group_command_as(config(&replacement), account, GroupCommand::List).await;
    assert_eq!(unnumbered(after.unwrap()), unnumbered(before));
    assert_eq!(
        group_command_as(config(&replacement), account, GroupCommand::ListDevices)
            .await
            .unwrap(),
        GroupReply::Devices {
            public_keys: vec![],
            names: Some(vec![]),
            link: None,
        }
    );
    assert!(matches!(
        group_command_as(config(&replacement), account, GroupCommand::IssueRecovery).await,
        Ok(GroupReply::RecoveryIssued { .. })
    ));
    assert!(
        group_command(config(&original), GroupCommand::IssueRecovery)
            .await
            .is_err()
    );
}

fn test_config(address: SocketAddr) -> AppConfig {
    let base = format!("http://{address}");
    AppConfig {
        environment: Environment::Development,
        trusted_proxy_hops: 0,
        bind_address: address,
        public_base_url: Url::parse(&base).expect("url"),
        allowed_origins: HashSet::from([base]),
        log_level: "off".into(),
        default_room_ttl: Duration::hours(2),
        maximum_room_ttl: Duration::hours(8),
        room_actor: RoomActorConfig::default(),
        room_token_hmac_key: SecretString::from(
            "test-room-token-hmac-key-at-least-32-characters".to_owned(),
        ),
        resume_token_hmac_key: SecretString::from(
            "test-resume-token-hmac-key-at-least-32-characters".to_owned(),
        ),
        websocket_auth_timeout: std::time::Duration::from_millis(500),
        websocket_heartbeat_interval: std::time::Duration::from_secs(30),
        websocket_heartbeat_timeout: std::time::Duration::from_secs(10),
        websocket_max_message_bytes: 262_144,
        sdp_max_bytes: 2_048,
        ice_candidate_max_bytes: 1_024,
        room_creation_rate_limit: 100,
        websocket_connection_rate_limit: 100,
        auth_rate_limit: 100,
        signal_rate_limit: 1_000,
        group_command_rate_limit: 1_000,
        turn: TurnConfig {
            urls: vec!["stun:turn.example.test:3478".into()],
            shared_secret: SecretString::from(
                "test-turn-shared-secret-at-least-32-characters".to_owned(),
            ),
            credential_ttl: Duration::hours(1),
        },
    }
}

fn presence_config(server: &TestServer, identity: &Identity) -> PresenceConfig {
    let signer = identity.clone();
    PresenceConfig {
        url: server.http_base.replacen("http://", "ws://", 1) + "/api/v1/presence",
        origin: server.http_base.clone(),
        public_key: identity.public_key().to_vec(),
        sign: Arc::new(move |message: &[u8]| signer.sign(message)),
    }
}

fn groups_config(server: &TestServer, identity: &Identity) -> PresenceConfig {
    let mut config = presence_config(server, identity);
    config.url = config.url.replace("/presence", "/groups");
    config
}

/// Waits until a friend `code` is reported online.
async fn wait_online(events: &mut UnboundedReceiver<PresenceEvent>, code: &str) {
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(3);
    while let Ok(Some(event)) = tokio::time::timeout_at(deadline, events.recv()).await {
        let friends = match event {
            PresenceEvent::Snapshot(friends) => friends,
            PresenceEvent::Update(friend) => vec![friend],
            _ => continue,
        };
        if friends.iter().any(|f| f.code == code && f.online) {
            return;
        }
    }
    panic!("did not see {code} come online");
}

#[tokio::test]
async fn mutually_added_sessions_see_each_other_online() {
    let server = spawn_server().await;
    let a = Identity::create("A", "device").expect("identity");
    let b = Identity::create("B", "device").expect("identity");

    let (session_a, mut events_a) = PresenceSession::connect(presence_config(&server, &a));
    let (session_b, mut events_b) = PresenceSession::connect(presence_config(&server, &b));

    session_a.subscribe(vec![b.friend_code()], "Ada");
    session_b.subscribe(vec![a.friend_code()], "Ben");

    wait_online(&mut events_a, &b.friend_code()).await;
    wait_online(&mut events_b, &a.friend_code()).await;

    session_a.stop();
    session_b.stop();
}

/// The first request that arrives, as the code and the name of whoever asks.
async fn wait_request(events: &mut UnboundedReceiver<PresenceEvent>) -> (String, Option<String>) {
    let found = async {
        loop {
            if let PresenceEvent::Requests { codes, names } = events.recv().await.expect("open")
                && let Some(code) = codes.first()
            {
                let known = names.into_iter().find(|known| known.code == *code);
                return (code.clone(), known.map(|known| known.name));
            }
        }
    };
    tokio::time::timeout(TIMEOUT, found)
        .await
        .expect("a request in time")
}

/// Waits until a friend goes by `name`.
async fn wait_name(events: &mut UnboundedReceiver<PresenceEvent>, code: &str, name: &str) {
    let found = async {
        loop {
            let friends = match events.recv().await.expect("open") {
                PresenceEvent::Snapshot(friends) => friends,
                PresenceEvent::Update(friend) => vec![friend],
                _ => continue,
            };
            let named = |friend: &FriendPresence| friend.name.as_deref() == Some(name);
            if friends.iter().any(|f| f.code == code && named(f)) {
                return;
            }
        }
    };
    tokio::time::timeout(TIMEOUT, found)
        .await
        .unwrap_or_else(|_| panic!("{code} never went by {name:?}"));
}

#[tokio::test]
async fn friends_and_people_who_are_asked_see_the_name_somebody_chose() {
    let server = spawn_server().await;
    let a = Identity::create("A", "device").expect("identity");
    let b = Identity::create("B", "device").expect("identity");
    let (session_a, mut events_a) = PresenceSession::connect(presence_config(&server, &a));
    let (session_b, mut events_b) = PresenceSession::connect(presence_config(&server, &b));

    // Only what can be shared leaves this computer.
    session_a.subscribe(vec![b.friend_code()], "  Ada\u{202e}  L ");
    let asked = wait_request(&mut events_b).await;
    assert_eq!(asked, (a.friend_code(), Some("Ada L".into())));

    session_b.subscribe(vec![a.friend_code()], "Ben");
    wait_name(&mut events_a, &b.friend_code(), "Ben").await;
    wait_name(&mut events_b, &a.friend_code(), "Ada L").await;
    session_a.subscribe(vec![b.friend_code()], "Ada Lovelace");
    wait_name(&mut events_b, &a.friend_code(), "Ada Lovelace").await;
    // Without a name again.
    session_a.subscribe(vec![b.friend_code()], "");
    wait_name(&mut events_b, &a.friend_code(), "").await;

    session_a.stop();
    session_b.stop();
}

const TIMEOUT: std::time::Duration = std::time::Duration::from_secs(5);

/// A client config aimed at an in-process presence endpoint whose answers
/// the test scripts; the signature is never checked there.
fn scripted_config(port: u16) -> PresenceConfig {
    PresenceConfig {
        url: format!("ws://127.0.0.1:{port}/api/v1/presence"),
        origin: format!("http://127.0.0.1:{port}"),
        public_key: vec![0; 32],
        sign: Arc::new(|_: &[u8]| [0; 64]),
    }
}

async fn send_presence(socket: &mut WebSocketStream<TcpStream>, message: &PresenceServerMessage) {
    socket
        .send(Message::text(
            serde_json::to_string(message).expect("serializes"),
        ))
        .await
        .expect("server can send");
}

async fn read_presence(socket: &mut WebSocketStream<TcpStream>) -> PresenceClientMessage {
    loop {
        let frame = tokio::time::timeout(TIMEOUT, socket.next())
            .await
            .expect("client sends in time")
            .expect("socket stays open")
            .expect("frame is readable");
        if let Message::Text(text) = frame {
            return serde_json::from_str(text.as_str()).expect("client speaks the protocol");
        }
    }
}

/// Accepts one connection and runs the handshake up to the hello, answering
/// it with `answer`. Returns the socket and when the connection arrived.
async fn scripted_handshake(
    listener: &TcpListener,
    answer: PresenceServerMessage,
) -> (WebSocketStream<TcpStream>, tokio::time::Instant) {
    let (stream, _) = tokio::time::timeout(TIMEOUT, listener.accept())
        .await
        .expect("the client dials in time")
        .expect("accepts a connection");
    let accepted_at = tokio::time::Instant::now();
    let mut socket = tokio_tungstenite::accept_async(stream)
        .await
        .expect("upgrades the connection");
    send_presence(
        &mut socket,
        &PresenceServerMessage::Challenge {
            protocol_version: PROTOCOL_VERSION,
            server_timestamp: "2026-01-01T00:00:00Z".into(),
            nonce: "nonce".into(),
        },
    )
    .await;
    assert!(matches!(
        read_presence(&mut socket).await,
        PresenceClientMessage::Hello { .. }
    ));
    send_presence(&mut socket, &answer).await;
    (socket, accepted_at)
}

fn ready() -> PresenceServerMessage {
    PresenceServerMessage::Ready {
        protocol_version: PROTOCOL_VERSION,
        server_timestamp: "2026-01-01T00:00:00Z".into(),
        code: "CODE".into(),
    }
}

/// The next state event, skipping everything else.
async fn next_state(events: &mut UnboundedReceiver<PresenceEvent>) -> PresenceState {
    loop {
        let event = tokio::time::timeout(TIMEOUT, events.recv())
            .await
            .expect("an event arrives in time")
            .expect("the event channel stays open");
        if let PresenceEvent::State(state) = event {
            return state;
        }
    }
}

#[tokio::test]
async fn retiring_a_signer_cancels_a_stalled_presence_handshake() {
    tokio::time::timeout(TIMEOUT, async {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let config = scripted_config(listener.local_addr().unwrap().port());
        let signer = std::sync::Arc::downgrade(&config.sign);
        let (session, mut events) = PresenceSession::connect(config);
        assert_eq!(next_state(&mut events).await, PresenceState::Connecting);
        let (stream, _) = listener.accept().await.unwrap();
        let mut socket = tokio_tungstenite::accept_async(stream).await.unwrap();
        // Deliberately withhold the challenge. The stale session must stop
        // before another server round trip or command-loop iteration.
        session.retire();
        assert!(events.recv().await.is_none());
        assert!(!matches!(socket.next().await, Some(Ok(Message::Text(_)))));
        assert!(signer.upgrade().is_none());
    })
    .await
    .expect("retire should interrupt the handshake");
}

/// Every handshake resets the backoff, so each of several drops in a row
/// reconnects within the shortest delay; and commands sent while waiting
/// neither cut the wait short nor get lost. Before, the delay kept doubling
/// across successful handshakes, and any command redialed at once.
#[tokio::test]
async fn presence_reconnects_promptly_after_every_drop_without_cutting_the_backoff_short() {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("binds");
    let port = listener.local_addr().expect("has an address").port();
    let (session, mut events) = PresenceSession::connect(scripted_config(port));
    assert_eq!(next_state(&mut events).await, PresenceState::Connecting);

    let mut subscribed: Vec<String> = Vec::new();
    let mut named = None;
    let mut lost_at = None;
    for round in 0..4 {
        let (mut socket, accepted_at) = scripted_handshake(&listener, ready()).await;
        if let Some(lost_at) = lost_at {
            let gap = accepted_at - lost_at;
            assert!(
                gap >= std::time::Duration::from_millis(375),
                "round {round}: redialed {gap:?} after the drop, inside the shortest backoff"
            );
            assert!(
                gap < std::time::Duration::from_millis(1_400),
                "round {round}: waited {gap:?}; the backoff did not reset after the handshake"
            );
        }
        assert_eq!(next_state(&mut events).await, PresenceState::Connected);
        assert!(matches!(
            read_presence(&mut socket).await,
            PresenceClientMessage::Subscribe { ref codes, ref name, .. }
                if *codes == subscribed && *name == named
        ));

        lost_at = Some(tokio::time::Instant::now());
        drop(socket);
        assert_eq!(next_state(&mut events).await, PresenceState::Reconnecting);
        subscribed = vec![format!("code-{round}")];
        named = Some(format!("Name {round}"));
        session.subscribe(subscribed.clone(), &format!("Name {round}"));
        session.announce(None);
    }

    session.stop();
    assert_eq!(next_state(&mut events).await, PresenceState::Closed);
}

/// Eight failed tries in a row take more than 30 seconds of waiting. Asked to
/// hurry, the session tries again each time at once, and never ends by it.
#[tokio::test]
async fn a_hurried_presence_connection_does_not_wait_for_its_next_try() {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("binds");
    let port = listener.local_addr().expect("has an address").port();
    let (session, mut events) = PresenceSession::connect(scripted_config(port));
    tokio::time::timeout(TIMEOUT, async {
        for _ in 0..8 {
            drop(listener.accept().await.expect("accepts a connection"));
            session.hurry();
        }
        let (mut socket, _) = scripted_handshake(&listener, ready()).await;
        // One that is there already has nothing to hurry about.
        session.hurry();
        session.subscribe(vec!["code".into()], "");
        let mut subscribed = Vec::new();
        while subscribed.is_empty() {
            if let PresenceClientMessage::Subscribe { codes, .. } = read_presence(&mut socket).await
            {
                subscribed = codes;
            }
        }
        for state in [
            PresenceState::Connecting,
            PresenceState::Reconnecting,
            PresenceState::Connected,
        ] {
            assert_eq!(next_state(&mut events).await, state);
        }
    })
    .await
    .expect("no wait between the tries");
}

/// A server that cannot verify this identity will never verify it: the
/// client reports `Failed` and stops instead of retrying forever.
#[tokio::test]
async fn a_refused_presence_identity_is_final() {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("binds");
    let port = listener.local_addr().expect("has an address").port();
    let (_session, mut events) = PresenceSession::connect(scripted_config(port));
    assert_eq!(next_state(&mut events).await, PresenceState::Connecting);

    let _socket = scripted_handshake(
        &listener,
        PresenceServerMessage::Error {
            protocol_version: PROTOCOL_VERSION,
            server_timestamp: "2026-01-01T00:00:00Z".into(),
            code: ErrorCode::AuthenticationFailed,
            message: "The presence identity could not be verified.".into(),
        },
    )
    .await;
    assert_eq!(next_state(&mut events).await, PresenceState::Failed);
    let closed = tokio::time::timeout(TIMEOUT, events.recv())
        .await
        .expect("the event channel closes in time");
    assert!(closed.is_none(), "nothing follows a final failure");
    assert!(
        tokio::time::timeout(std::time::Duration::from_secs(1), listener.accept())
            .await
            .is_err(),
        "the client redialed after a final failure"
    );
}

/// A configuration that cannot even form a request is a failure, not a
/// deliberate close.
#[tokio::test]
async fn an_unusable_presence_endpoint_fails() {
    let (_session, mut events) = PresenceSession::connect(PresenceConfig {
        url: "not a url".into(),
        ..scripted_config(1)
    });
    assert_eq!(next_state(&mut events).await, PresenceState::Failed);
}

#[tokio::test]
async fn group_socket_handles_idle_heartbeats_and_rejects_a_previous_reply() {
    use clarity_protocol::{GroupCommand, GroupReply, GroupRequest, GroupResponse, GroupResult};
    let (session, mut socket) = scripted_groups().await;
    let response = serde_json::to_string(&GroupResponse {
        can_create_group: None,
        links: None,
        request_id: 1,
        result: GroupResult::Ok {
            reply: GroupReply::Snapshot { groups: vec![] },
        },
    })
    .unwrap();
    for id in [1, 2] {
        socket
            .send(Message::Ping(vec![id as u8].into()))
            .await
            .unwrap();
        assert_eq!(
            tokio::time::timeout(TIMEOUT, socket.next())
                .await
                .unwrap()
                .unwrap()
                .unwrap(),
            Message::Pong(vec![id as u8].into())
        );
        let (tx, rx) = tokio::sync::oneshot::channel();
        session.submit(GroupCommand::List, tx).unwrap();
        let frame = tokio::time::timeout(TIMEOUT, socket.next())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        let request: GroupRequest = serde_json::from_str(frame.to_text().unwrap()).unwrap();
        assert_eq!(request.request_id, id);
        socket.send(Message::text(response.clone())).await.unwrap();
        let reply = tokio::time::timeout(TIMEOUT, rx).await.unwrap();
        if id == 1 {
            assert!(matches!(reply, Ok(Ok(GroupReply::Snapshot { .. }))));
        } else {
            assert!(reply.is_err());
        }
    }
    tokio::time::timeout(TIMEOUT, session.closed())
        .await
        .unwrap();
    assert!(
        session
            .submit(GroupCommand::List, tokio::sync::oneshot::channel().0)
            .is_err()
    );
}

async fn scripted_groups() -> (
    clarity_client::presence::GroupSession,
    WebSocketStream<TcpStream>,
) {
    use clarity_client::presence::GroupSession;
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mut config = scripted_config(listener.local_addr().unwrap().port());
    config.url = config.url.replace("/presence", "/groups");
    let code = clarity_protocol::code::encode(&config.public_key);
    let session = GroupSession::start(&tokio::runtime::Handle::current(), config, None, || {});
    let (socket, _) = scripted_handshake(
        &listener,
        PresenceServerMessage::Ready {
            protocol_version: PROTOCOL_VERSION,
            server_timestamp: "2026-01-01T00:00:00Z".into(),
            code,
        },
    )
    .await;

    (session, socket)
}

#[tokio::test]
async fn roster_pushes_do_not_claim_pending_replies_or_survive_a_new_list() {
    use clarity_protocol::{GroupCommand, GroupReply, GroupResponse, GroupResult};
    let (mut session, mut socket) = scripted_groups().await;
    let snapshot = |request_id| {
        Message::text(
            serde_json::to_string(&GroupResponse {
                can_create_group: None,
                links: None,
                request_id,
                result: GroupResult::Ok {
                    reply: GroupReply::Snapshot { groups: vec![] },
                },
            })
            .unwrap(),
        )
    };
    for id in 1..=2 {
        let (tx, rx) = tokio::sync::oneshot::channel();
        session.submit(GroupCommand::List, tx).unwrap();
        assert!(matches!(
            tokio::time::timeout(TIMEOUT, socket.next()).await.unwrap(),
            Some(Ok(Message::Text(_)))
        ));
        socket.send(snapshot(0)).await.unwrap();
        tokio::time::timeout(TIMEOUT, async {
            while session.pending_roster().is_none() {
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("revocations must reach the desktop before the reply");
        assert!(session.pending_roster().is_none());
        assert!(session.take_roster().is_some());
        assert!(session.pending_roster().is_none());
        socket.send(snapshot(0)).await.unwrap();
        socket.send(snapshot(id)).await.unwrap();
        assert!(matches!(
            tokio::time::timeout(TIMEOUT, rx).await.unwrap().unwrap(),
            Ok(GroupReply::Snapshot { .. })
        ));
        assert!(session.take_roster().is_none());
        socket.send(snapshot(0)).await.unwrap();
        tokio::time::timeout(TIMEOUT, async {
            while session.take_roster().is_none() {
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
        assert!(session.take_roster().is_none());
    }
}

#[tokio::test]
async fn leaving_groups_cancels_an_outstanding_command_and_releases_the_socket() {
    let (session, mut socket) = scripted_groups().await;
    let (tx, rx) = tokio::sync::oneshot::channel();
    session
        .submit(clarity_protocol::GroupCommand::List, tx)
        .unwrap();
    let frame = tokio::time::timeout(TIMEOUT, socket.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert!(frame.is_text());
    drop(session);
    assert!(tokio::time::timeout(TIMEOUT, rx).await.unwrap().is_err());
    assert!(matches!(
        tokio::time::timeout(TIMEOUT, socket.next()).await.unwrap(),
        None | Some(Err(_) | Ok(Message::Close(_)))
    ));
}

#[tokio::test]
async fn voice_policy_close_survives_idle_and_pending_requests() {
    use clarity_protocol::{GroupCommand, GroupError};
    use tokio_tungstenite::tungstenite::protocol::CloseFrame;
    for (code, expected) in [
        (4003, GroupError::Forbidden),
        (1008, GroupError::Forbidden),
        (1001, GroupError::Unavailable),
    ] {
        for pending in [false, true] {
            let (session, mut socket) = scripted_groups().await;
            let (tx, rx) = tokio::sync::oneshot::channel();
            if pending {
                session.submit(GroupCommand::RefreshVoice, tx).unwrap();
                assert!(matches!(
                    tokio::time::timeout(TIMEOUT, socket.next()).await.unwrap(),
                    Some(Ok(Message::Text(_)))
                ));
            }
            socket
                .send(Message::Close(Some(CloseFrame {
                    code: code.into(),
                    reason: "".into(),
                })))
                .await
                .unwrap();
            assert_eq!(
                tokio::time::timeout(TIMEOUT, session.closed())
                    .await
                    .unwrap(),
                expected
            );
            assert_eq!(session.closed().await, expected);
            if pending && expected == GroupError::Forbidden {
                assert!(matches!(rx.await, Ok(Err(GroupError::Forbidden))));
            }
        }
    }
}

#[tokio::test]
async fn an_alert_socket_requires_authority_and_cannot_modify_the_account() {
    use clarity_client::presence::{GroupSession, group_command, group_creator_key};
    use clarity_protocol::{GroupCommand as Cmd, GroupError, GroupReply};

    let owner = Identity::create("Reader", "primary").unwrap();
    let linked = Identity::create("Reader", "desktop").unwrap();
    let server = spawn_with_creator(Some(owner.public_key())).await;
    let config = |identity: &Identity| {
        let mut c = presence_config(&server, identity);
        c.url = c.url.replace("/presence", "/groups");
        c
    };
    let subscribe = async |identity: &Identity, primary| {
        let session = GroupSession::start_alerts(
            &tokio::runtime::Handle::current(),
            config(identity),
            primary,
            || {},
        );
        let (tx, rx) = tokio::sync::oneshot::channel();
        session.submit(Cmd::List, tx).unwrap();
        (
            session,
            tokio::time::timeout(TIMEOUT, rx).await.unwrap().unwrap(),
        )
    };
    let primary = Some(owner.public_key());
    let (_, denied) = subscribe(&linked, primary).await;
    assert_eq!(denied, Err(GroupError::Forbidden));
    group_command(
        config(&owner),
        Cmd::Create {
            name: "Group".into(),
        },
    )
    .await
    .unwrap();
    let public_key = group_creator_key(linked.public_key());
    group_command(
        config(&owner),
        Cmd::LinkDevice {
            public_key: public_key.clone(),
        },
    )
    .await
    .unwrap();
    let (active, initial) = subscribe(&linked, primary).await;
    assert!(matches!(initial, Ok(GroupReply::Snapshot { .. })));
    let (mut backup, conflict) = subscribe(&owner, None).await;
    assert_eq!(conflict, Err(GroupError::Conflict));
    group_command(config(&owner), Cmd::RevokeDevice { public_key })
        .await
        .unwrap();
    assert_eq!(
        tokio::time::timeout(TIMEOUT, active.closed())
            .await
            .unwrap(),
        GroupError::Forbidden
    );
    tokio::time::timeout(TIMEOUT, async {
        while backup.take_roster().is_none() {
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("revoking the owner must release the alert slot");
    let (tx, _rx) = tokio::sync::oneshot::channel();
    backup
        .submit(
            Cmd::Create {
                name: "Not allowed".into(),
            },
            tx,
        )
        .unwrap();
    tokio::time::timeout(TIMEOUT, backup.closed())
        .await
        .unwrap();
    let Ok(GroupReply::Snapshot { groups }) = group_command(config(&owner), Cmd::List).await else {
        panic!()
    };
    assert_eq!(groups.len(), 1);
}

#[tokio::test]
async fn linked_alert_subscription_tracks_mentions_muting_and_reads_from_another_device() {
    use clarity_client::presence::{GroupSession, group_command, group_creator_key};
    use clarity_protocol::{ChannelKind, GroupCommand as Cmd, GroupReply, NotificationMode};
    let owner = Identity::create("Reader", "primary").unwrap();
    let device = Identity::create("Reader", "desktop").unwrap();
    let guest = Identity::create("Sender", "desktop").unwrap();
    let server = spawn_with_creator(Some(owner.public_key())).await;
    let config = |identity: &Identity| {
        let mut c = presence_config(&server, identity);
        c.url = c.url.replace("/presence", "/groups");
        c
    };
    let send = |command| group_command(config(&owner), command);
    let GroupReply::Snapshot { groups } = send(Cmd::Create {
        name: "Friends".into(),
    })
    .await
    .unwrap() else {
        panic!()
    };
    let group_id = groups[0].id.clone();
    let channel_id = groups[0]
        .channels
        .iter()
        .find(|c| c.kind == ChannelKind::Text)
        .unwrap()
        .id
        .clone();
    let GroupReply::InviteCreated { token, .. } = send(Cmd::CreateInvite {
        group_id: group_id.clone(),
        ttl_seconds: 3600,
    })
    .await
    .unwrap() else {
        panic!()
    };
    group_command(config(&guest), Cmd::Redeem { token })
        .await
        .unwrap();
    send(Cmd::LinkDevice {
        public_key: group_creator_key(device.public_key()),
    })
    .await
    .unwrap();
    let wake = Arc::new(tokio::sync::Notify::new());
    let signal = wake.clone();
    let mut session = GroupSession::start_alerts(
        &tokio::runtime::Handle::current(),
        config(&device),
        Some(owner.public_key()),
        move || signal.notify_one(),
    );
    let (tx, rx) = tokio::sync::oneshot::channel();
    session.submit(Cmd::List, tx).unwrap();
    assert!(matches!(rx.await.unwrap(), Ok(GroupReply::Snapshot { .. })));
    let rt = tokio::runtime::Handle::current();
    let mut standby = GroupSession::start_alerts(&rt, config(&owner), None, || {});
    let (tx, rx) = tokio::sync::oneshot::channel();
    standby.submit(Cmd::List, tx).unwrap();
    assert!(matches!(
        rx.await.unwrap(),
        Err(clarity_protocol::GroupError::Conflict)
    ));
    // The foreground watch must see every change regardless of alert ownership.
    let mut foreground = GroupSession::start(&rt, config(&owner), None, || {});
    let (tx, rx) = tokio::sync::oneshot::channel();
    foreground.submit(Cmd::List, tx).unwrap();
    assert!(matches!(rx.await.unwrap(), Ok(GroupReply::Snapshot { .. })));
    let wait_for_count = async |watch: &mut GroupSession, unread| {
        tokio::time::timeout(TIMEOUT, async {
            loop {
                if let Some(groups) = watch.take_roster()
                    && groups[0]
                        .channels
                        .iter()
                        .any(|c| c.id == channel_id && c.unread == Some(unread))
                {
                    return;
                }
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
        })
        .await
        .expect("expected an authorized roster");
    };
    let change = |mode| {
        send(Cmd::SetNotifications {
            group_id: group_id.clone(),
            channel_id: channel_id.clone(),
            mode,
        })
    };
    let mut check = async |mode, unread, mentions| {
        tokio::time::timeout(TIMEOUT, async {
            loop {
                wake.notified().await;
                if let Some(groups) = session.take_roster()
                    && let Some(c) = groups[0].channels.iter().find(|c| c.id == channel_id)
                    && (c.notification_mode, c.unread, c.mentions)
                        == (Some(mode), Some(unread), Some(mentions))
                {
                    break;
                }
            }
        })
        .await
        .expect("matching activity update");
    };
    change(NotificationMode::Mentions).await.unwrap();
    check(NotificationMode::Mentions, 0, 0).await;
    let GroupReply::Messages { messages, .. } = group_command(
        config(&guest),
        Cmd::PostMessage {
            group_id: group_id.clone(),
            channel_id: channel_id.clone(),
            body: format!("Hi @{}", owner.friend_code()),
            nonce: uuid::Uuid::new_v4().to_string(),
            reply_to: None,
        },
    )
    .await
    .unwrap() else {
        panic!()
    };
    check(NotificationMode::Mentions, 1, 1).await;
    wait_for_count(&mut foreground, 1).await;
    assert!(standby.take_roster().is_none());
    change(NotificationMode::Muted).await.unwrap();
    check(NotificationMode::Muted, 1, 1).await;
    send(Cmd::MarkRead {
        group_id: group_id.clone(),
        channel_id: channel_id.clone(),
        through: messages.last().unwrap().id.clone(),
    })
    .await
    .unwrap();
    check(NotificationMode::Muted, 0, 0).await;
    wait_for_count(&mut foreground, 0).await;
    assert!(standby.take_roster().is_none());
    assert!(!standby.is_closed());
    drop(session);
    // No further write is needed to trigger promotion.
    wait_for_count(&mut standby, 0).await;
    change(NotificationMode::All).await.unwrap();
    let mut returning =
        GroupSession::start_alerts(&rt, config(&device), Some(owner.public_key()), || {});
    let (tx, rx) = tokio::sync::oneshot::channel();
    returning.submit(Cmd::List, tx).unwrap();
    assert!(matches!(
        rx.await.unwrap(),
        Err(clarity_protocol::GroupError::Conflict)
    ));
    group_command(
        config(&guest),
        Cmd::PostMessage {
            group_id: group_id.clone(),
            channel_id: channel_id.clone(),
            body: "After handoff".into(),
            nonce: uuid::Uuid::new_v4().to_string(),
            reply_to: None,
        },
    )
    .await
    .unwrap();
    wait_for_count(&mut standby, 1).await;
    wait_for_count(&mut foreground, 1).await;
    assert!(returning.take_roster().is_none());
    send(Cmd::RevokeDevice {
        public_key: group_creator_key(device.public_key()),
    })
    .await
    .unwrap();
    assert_eq!(
        tokio::time::timeout(TIMEOUT, returning.closed())
            .await
            .unwrap(),
        clarity_protocol::GroupError::Forbidden
    );
}

/// Whoever runs a server has to turn groups on. Until then it has no such
/// address, and that is a different answer than none at all.
#[tokio::test]
async fn a_server_without_groups_is_not_mistaken_for_one_that_cannot_be_reached() {
    use clarity_client::presence::{GroupSession, SessionEnd};
    use clarity_protocol::GroupError;

    async fn end(port: u16) -> Option<SessionEnd> {
        let mut config = scripted_config(port);
        config.url = config.url.replace("/presence", "/groups");
        let rt = tokio::runtime::Handle::current();
        let session = GroupSession::start(&rt, config, None, || {});
        let reason = tokio::time::timeout(TIMEOUT, session.closed()).await;
        assert_eq!(reason, Ok(GroupError::Unavailable));
        session.ended()
    }

    let server = spawn_server().await;
    let port = server.http_base.rsplit(':').next().unwrap().parse();
    assert_eq!(end(port.unwrap()).await, Some(SessionEnd::NotEnabled));

    // A proxy answers for a server that is only restarting.
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let (mut socket, _) = listener.accept().await.unwrap();
        let _ = socket.read(&mut [0; 4096]).await.unwrap();
        let answer = b"HTTP/1.1 502 Bad Gateway\r\nContent-Length: 0\r\n\r\n";
        socket.write_all(answer).await.unwrap();
    });
    let lost = SessionEnd::Closed(GroupError::Unavailable);
    assert_eq!(end(port).await, Some(lost));
}

#[tokio::test]
async fn an_invitation_shows_its_group_until_somebody_uses_it() {
    use clarity_client::presence::{Previewed, group_command, preview_invitation};
    use clarity_protocol::{GroupCommand, GroupReply};
    let owner = Identity::create("Mara", "desktop").unwrap();
    let guest = Identity::create("Guest", "desktop").unwrap();
    let server = spawn_with_creator(Some(owner.public_key())).await;
    let base = Url::parse(&server.http_base).unwrap();
    let config = |identity: &Identity| groups_config(&server, identity);
    let name = "Weekend crew".to_owned();
    let created = group_command(config(&owner), GroupCommand::Create { name }).await;
    let group_id = match created {
        Ok(GroupReply::Snapshot { groups }) => groups[0].id.clone(),
        _ => panic!("no group"),
    };
    let named = GroupCommand::SetProfile {
        name: "Mara".into(),
    };
    group_command(config(&owner), named).await.unwrap();
    let invite = GroupCommand::CreateInvite {
        group_id: group_id.clone(),
        ttl_seconds: 3600,
    };
    let Ok(GroupReply::InviteCreated { token, .. }) = group_command(config(&owner), invite).await
    else {
        panic!("no invitation")
    };
    // Looking uses nothing up.
    for _ in 0..2 {
        let Previewed::Offered(offer) = preview_invitation(&base, token.clone()).await else {
            panic!("no offer")
        };
        assert_eq!(offer.id, group_id);
        assert_eq!((offer.group.as_str(), offer.members), ("Weekend crew", 1));
        assert_eq!((offer.from.as_deref(), offer.full), (Some("Mara"), false));
    }
    let join = GroupCommand::Redeem {
        token: token.clone(),
    };
    group_command(config(&guest), join).await.unwrap();
    for code in [token, "0".repeat(32)] {
        assert!(preview_invitation(&base, code).await == Previewed::Gone);
    }
}

/// Answers one HTTP request with these bytes, and returns what was asked.
async fn answer_once(answer: String) -> (Url, tokio::task::JoinHandle<String>) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let asked = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut asked = String::new();
        while !asked.ends_with('}') {
            let mut part = [0; 4096];
            let read = socket.read(&mut part).await.unwrap();
            assert_ne!(read, 0, "the request ended early");
            asked.push_str(std::str::from_utf8(&part[..read]).unwrap());
        }
        socket.write_all(answer.as_bytes()).await.unwrap();
        asked
    });
    let address = format!("http://127.0.0.1:{port}");
    (Url::parse(&address).unwrap(), asked)
}

#[tokio::test]
async fn a_server_that_says_nothing_about_an_invitation_is_not_a_refusal() {
    use clarity_client::presence::{Previewed, preview_invitation};
    let code = "0f1e2d3c4b5a49788796a5b4c3d2e1f0";
    // This one has no such address, as from before links.
    let older = spawn_server().await;
    let older = Url::parse(&older.http_base).unwrap();
    assert!(preview_invitation(&older, code.into()).await == Previewed::Untold);

    let answer = |status: &str, head: &str, body: &str| {
        let length = body.len();
        format!("HTTP/1.1 {status}\r\n{head}Content-Length: {length}\r\n\r\n{body}")
    };
    let limited = r#"{"code":"rate_limited","message":"","requestId":""}"#;
    for (answer, expected) in [
        (answer("502 Bad Gateway", "", ""), Previewed::Busy),
        (
            answer("429 Too Many Requests", "", limited),
            Previewed::Busy,
        ),
        (answer("200 OK", "", "<html>"), Previewed::Busy),
        (answer("404 Not Found", "", "<html>"), Previewed::Untold),
    ] {
        let (server, asked) = answer_once(answer).await;
        assert!(preview_invitation(&server, code.into()).await == expected);
        // The code is in the body and not in the address.
        let asked = asked.await.unwrap();
        let (head, body) = asked.split_once("\r\n\r\n").unwrap();
        assert!(head.starts_with("POST /api/v1/groups/invitation HTTP/1.1"));
        assert!(!head.contains(code) && body.contains(code));
    }

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let nobody = format!("http://{}", listener.local_addr().unwrap());
    drop(listener);
    let nobody = Url::parse(&nobody).unwrap();
    assert!(preview_invitation(&nobody, code.into()).await == Previewed::Offline);
}

/// The code opens a group on this server, and nobody else may see it.
#[tokio::test]
async fn an_invitation_is_not_carried_to_another_server() {
    use clarity_client::presence::{Previewed, preview_invitation};
    let other = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let elsewhere = other.local_addr().unwrap();
    let answer = format!(
        "HTTP/1.1 307 Temporary Redirect\r\nLocation: http://{elsewhere}/\r\nContent-Length: 0\r\n\r\n"
    );
    let (server, asked) = answer_once(answer).await;
    assert!(preview_invitation(&server, "0".repeat(32)).await == Previewed::Busy);
    asked.await.unwrap();
    let visited = tokio::time::timeout(std::time::Duration::from_millis(200), other.accept());
    assert!(visited.await.is_err());
}

#[tokio::test]
async fn a_code_lets_one_more_device_into_an_account() {
    use clarity_client::presence::{
        Redeemed, group_command, group_command_as, group_creator_key, redeem_device_link,
    };
    use clarity_protocol::{GroupCommand, GroupError, GroupReply};
    let owner = Identity::create("Mara", "desktop").unwrap();
    let laptop = Identity::create("", "laptop").unwrap();
    let phone = Identity::create("", "phone").unwrap();
    let server = spawn_with_creator(Some(owner.public_key())).await;
    let config = |identity: &Identity| groups_config(&server, identity);
    let ask = |command| group_command(config(&owner), command);
    let name = "Weekend crew".to_owned();
    ask(GroupCommand::Create { name }).await.unwrap();
    ask(GroupCommand::SetProfile {
        name: "Mara".into(),
    })
    .await
    .unwrap();
    let Ok(GroupReply::DeviceLinkIssued { id, code, seconds }) =
        ask(GroupCommand::IssueDeviceLink).await
    else {
        panic!("no code")
    };
    assert_eq!(seconds, 600);
    let redeem = |identity: &Identity, name: &str| {
        redeem_device_link(config(identity), code.clone(), Some(name.to_owned()))
    };
    let own = redeem(&owner, "Desktop").await;
    assert_eq!(own, Redeemed::Refused(GroupError::Invalid));
    let linked = Redeemed::Linked {
        account: owner.public_key(),
        name: Some("Mara".into()),
    };
    // The second time stands for a device that did not get its answer.
    for _ in 0..2 {
        assert_eq!(redeem(&laptop, "Windows computer").await, linked);
    }
    let late = redeem(&phone, "Phone").await;
    assert_eq!(late, Redeemed::Refused(GroupError::InvalidInvite));
    let key = group_creator_key(laptop.public_key());
    assert_eq!(
        ask(GroupCommand::ListDevices).await,
        Ok(GroupReply::Devices {
            public_keys: vec![key.clone()],
            names: Some(vec![clarity_protocol::DeviceName {
                public_key: key.clone(),
                name: "Windows computer".into(),
            }]),
            link: Some(clarity_protocol::DeviceLink {
                id,
                used_by: Some(key),
            }),
        })
    );
    let list = group_command_as(
        config(&laptop),
        Some(owner.public_key()),
        GroupCommand::List,
    );
    assert!(matches!(list.await, Ok(GroupReply::Snapshot { groups }) if groups.len() == 1));
}

/// Older servers close the socket on a command that they don't know.
#[tokio::test]
async fn a_server_from_before_the_codes_does_not_get_one() {
    use clarity_client::presence::{Redeemed, redeem_device_link};
    use clarity_protocol::{GroupCommand, GroupReply, GroupRequest, GroupResponse, GroupResult};
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mut config = scripted_config(listener.local_addr().unwrap().port());
    config.url = config.url.replace("/presence", "/groups");
    let ready = PresenceServerMessage::Ready {
        protocol_version: PROTOCOL_VERSION,
        server_timestamp: "2026-01-01T00:00:00Z".into(),
        code: clarity_protocol::code::encode(&config.public_key),
    };
    let redeemed = tokio::spawn(redeem_device_link(config, "K7QM4RTX9P".into(), None));
    let (mut socket, _) = scripted_handshake(&listener, ready).await;
    let frame = tokio::time::timeout(TIMEOUT, socket.next()).await.unwrap();
    let frame = frame.unwrap().unwrap();
    let request: GroupRequest = serde_json::from_str(frame.to_text().unwrap()).unwrap();
    assert_eq!(request.command, GroupCommand::List);
    let response = GroupResponse {
        request_id: request.request_id,
        result: GroupResult::Ok {
            reply: GroupReply::Snapshot { groups: vec![] },
        },
        can_create_group: Some(false),
        links: None,
    };
    let response = Message::text(serde_json::to_string(&response).unwrap());
    socket.send(response).await.unwrap();
    assert_eq!(redeemed.await.unwrap(), Redeemed::Outdated);
    // It hangs up without another word.
    let last = tokio::time::timeout(TIMEOUT, socket.next()).await.unwrap();
    assert!(!matches!(last, Some(Ok(Message::Text(_)))));
}

/// A device that lost its answer may try the same code again, and one that
/// never sent it has nothing to fear.
#[tokio::test]
async fn a_lost_answer_is_told_from_a_server_that_was_never_reached() {
    use clarity_client::presence::{Redeemed, redeem_device_link};
    use clarity_protocol::{GroupError, GroupRequest, GroupResponse, GroupResult};
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mut config = scripted_config(listener.local_addr().unwrap().port());
    config.url = config.url.replace("/presence", "/groups");
    let ready = PresenceServerMessage::Ready {
        protocol_version: PROTOCOL_VERSION,
        server_timestamp: "2026-01-01T00:00:00Z".into(),
        code: clarity_protocol::code::encode(&config.public_key),
    };
    let start = || redeem_device_link(config.clone(), "K7QM4RTX9P".into(), None);
    let redeemed = tokio::spawn(start());
    let (mut socket, _) = scripted_handshake(&listener, ready).await;
    let frame = tokio::time::timeout(TIMEOUT, socket.next()).await.unwrap();
    let frame = frame.unwrap().unwrap();
    let request: GroupRequest = serde_json::from_str(frame.to_text().unwrap()).unwrap();
    // A device whose own account is refused can still be linked.
    let response = GroupResponse {
        request_id: request.request_id,
        result: GroupResult::Error {
            error: GroupError::Forbidden,
        },
        can_create_group: None,
        links: Some(true),
    };
    let response = Message::text(serde_json::to_string(&response).unwrap());
    socket.send(response).await.unwrap();
    let frame = tokio::time::timeout(TIMEOUT, socket.next()).await.unwrap();
    assert!(frame.unwrap().unwrap().is_text());
    drop(socket);
    assert_eq!(redeemed.await.unwrap(), Redeemed::Lost);
    drop(listener);
    assert_eq!(start().await, Redeemed::Offline);
}
