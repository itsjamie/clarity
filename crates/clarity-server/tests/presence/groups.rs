use super::*;
#[path = "attachments.rs"]
mod attachments;
#[path = "gifs.rs"]
mod gifs;
#[path = "group_load.rs"]
mod group_load;
#[path = "links.rs"]
mod links;
#[path = "profiles.rs"]
mod profiles;
#[path = "reactions.rs"]
mod reactions;
use clarity_protocol::{
    GroupCommand as Cmd, GroupError, GroupReply, GroupRequest, GroupResponse, GroupResult,
    GroupSnapshot, IDENTITY_CONTEXT_GROUPS,
};

async fn start(path: &std::path::Path, creator: &Identity) -> (TestServer, AppState) {
    start_configured(path, creator, |_| {}).await
}

async fn start_configured(
    path: &std::path::Path,
    creator: &Identity,
    configure: impl FnOnce(&mut AppConfig),
) -> (TestServer, AppState) {
    start_with_gifs(path, creator, configure, "off").await
}

async fn start_with_gifs(
    path: &std::path::Path,
    creator: &Identity,
    configure: impl FnOnce(&mut AppConfig),
    gifs: &str,
) -> (TestServer, AppState) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let mut config = test_config(address);
    configure(&mut config);
    let state = AppState::new(config)
        .with_groups(
            path,
            creator.key_pair.public_key().as_ref().try_into().unwrap(),
        )
        .unwrap()
        .with_gifs(gifs)
        .unwrap();
    let app = build_router(state.clone()).into_make_service_with_connect_info::<SocketAddr>();
    let task = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (
        TestServer {
            base_url: format!("http://{address}"),
            task,
        },
        state,
    )
}

async fn hello(server: &TestServer, identity: &Identity, context: &str) -> ClientWebSocket {
    hello_with_query(server, identity, context, "").await
}

async fn hello_with_query(
    server: &TestServer,
    identity: &Identity,
    context: &str,
    query: &str,
) -> ClientWebSocket {
    hello_with(server, identity, context, query, false).await
}

async fn hello_with(
    server: &TestServer,
    identity: &Identity,
    context: &str,
    query: &str,
    alerts: bool,
) -> ClientWebSocket {
    let mut request = format!("ws://{}/api/v1/groups{query}", server.host())
        .into_client_request()
        .unwrap();
    request
        .headers_mut()
        .insert("origin", server.base_url.parse().unwrap());
    if alerts {
        request
            .headers_mut()
            .insert("x-clarity-alerts", "1".parse().unwrap());
    }
    let mut socket = connect_async(request).await.unwrap().0;
    let PresenceServerMessage::Challenge { nonce, .. } = recv(&mut socket).await else {
        panic!()
    };
    let payload = clarity_protocol::identity_challenge_payload(context, server.host(), &nonce);
    send(
        &mut socket,
        serde_json::json!({
            "type":"presence:hello", "protocolVersion":PROTOCOL_VERSION,
            "publicKey":identity.public_key_b64(), "signature":identity.sign_b64(&payload)
        }),
    )
    .await;
    socket
}

async fn login(server: &TestServer, identity: &Identity) -> ClientWebSocket {
    let mut socket = hello(server, identity, IDENTITY_CONTEXT_GROUPS).await;
    assert!(
        matches!(recv(&mut socket).await, PresenceServerMessage::Ready { code, .. } if code == identity.code())
    );
    socket
}

async fn run(socket: &mut ClientWebSocket, command: Cmd) -> Result<GroupReply, GroupError> {
    run_as(socket, command, None).await
}

async fn run_as(
    socket: &mut ClientWebSocket,
    command: Cmd,
    acting_for: Option<String>,
) -> Result<GroupReply, GroupError> {
    send(
        socket,
        serde_json::to_value(GroupRequest {
            acting_for,
            request_id: 42,
            command,
        })
        .unwrap(),
    )
    .await;
    let frame = tokio::time::timeout(std::time::Duration::from_secs(3), async {
        loop {
            let frame = socket.next().await.unwrap().unwrap();
            if frame.is_ping() {
                socket.flush().await.unwrap();
                continue;
            }
            break frame;
        }
    })
    .await
    .unwrap();
    let response: GroupResponse = serde_json::from_str(frame.to_text().unwrap()).unwrap();
    assert_eq!(response.request_id, 42);
    match response.result {
        GroupResult::Ok { reply } => Ok(reply),
        GroupResult::Error { error } => Err(error),
    }
}

async fn list(socket: &mut ClientWebSocket) -> Vec<GroupSnapshot> {
    let GroupReply::Snapshot { groups } = run(socket, Cmd::List).await.unwrap() else {
        panic!()
    };
    groups
}

/// A reply without the numbers that belong to one connection.
fn unnumbered(mut reply: GroupReply) -> GroupReply {
    match &mut reply {
        GroupReply::Snapshot { groups } => {
            for channel in groups.iter_mut().flat_map(|group| &mut group.channels) {
                channel.activity = None;
            }
        }
        GroupReply::Messages { activity, .. } => *activity = None,
        _ => {}
    }
    reply
}

#[tokio::test]
async fn shared_group_budget_does_not_raise_the_per_socket_limit() {
    use tower::ServiceExt;
    let owner = Identity::new();
    let (server, state) = start_configured(":memory:".as_ref(), &owner, |config| {
        config.signal_rate_limit = 2;
        config.group_command_rate_limit = 3;
    })
    .await;
    let mut a = login(&server, &owner).await;
    let mut b = login(&server, &Identity::new()).await;
    for _ in 0..2 {
        assert!(list(&mut a).await.is_empty());
    }
    assert_eq!(run(&mut a, Cmd::List).await, Err(GroupError::RateLimited));
    assert!(list(&mut b).await.is_empty());
    assert_eq!(run(&mut b, Cmd::List).await, Err(GroupError::RateLimited));
    let response = clarity_server::metrics::router(state)
        .oneshot(
            http::Request::get("/metrics")
                .body(axum::body::Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let bytes = axum::body::to_bytes(response.into_body(), 8192)
        .await
        .unwrap();
    assert!(
        std::str::from_utf8(&bytes)
            .unwrap()
            .lines()
            .any(|l| l == "clarity_group_rate_limited_total 2")
    );
}

#[tokio::test]
async fn private_metrics_count_unavailable_voice_without_exposing_the_request() {
    use tower::ServiceExt;
    let owner = Identity::new();
    let (server, state) = start(std::path::Path::new(":memory:"), &owner).await;
    let mut socket = login(&server, &owner).await;
    let result = run(
        &mut socket,
        Cmd::JoinVoice {
            group_id: "private-group".into(),
            channel_id: "private-channel".into(),
        },
    )
    .await;
    assert!(matches!(result, Err(GroupError::Unavailable)));
    let response = clarity_server::metrics::router(state)
        .oneshot(
            http::Request::get("/metrics")
                .body(axum::body::Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let bytes = axum::body::to_bytes(response.into_body(), 8192)
        .await
        .unwrap();
    let text = std::str::from_utf8(&bytes).unwrap();
    let receipt = text
        .lines()
        .find_map(|line| line.strip_prefix("clarity_group_backup_verified_timestamp_seconds "))
        .expect("group monitoring must report backup status");
    assert!(receipt.parse::<u64>().is_ok());
    for expected in [
        "clarity_group_voice_enabled 0",
        "clarity_group_voice_peer_microphone_links 0",
        "clarity_group_voice_sfu_screen_sources 0",
        "clarity_group_voice_capacity_links 0",
        "clarity_group_worker_up 1",
        "clarity_group_unavailable_total 1",
    ] {
        assert!(text.lines().any(|line| line == expected));
    }
    assert!(!text.contains("private-"));
    assert!(!text.contains(&owner.public_key_b64()));
    assert!(!text.contains(&owner.code()));
}

#[tokio::test]
async fn stale_group_pongs_and_other_frames_cannot_extend_the_voice_lease() {
    use std::time::Duration;
    let owner = Identity::new();
    let (server, _state) = start_configured(std::path::Path::new(":memory:"), &owner, |config| {
        config.websocket_heartbeat_interval = Duration::from_millis(90);
        config.websocket_heartbeat_timeout = Duration::from_millis(330);
    })
    .await;
    let mut socket = login(&server, &owner).await;
    let ping = tokio::time::timeout(Duration::from_secs(2), socket.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    let Message::Ping(first) = ping else {
        panic!("missing ping")
    };
    assert!(!first.is_empty());
    // Replace tungstenite's queued automatic reply with the wrong payload.
    socket
        .send(Message::Pong(b"stale".to_vec().into()))
        .await
        .unwrap();
    let mut tick = tokio::time::interval(Duration::from_millis(40));
    tokio::time::timeout(Duration::from_secs(2),async {
        loop {
            tokio::select! {
                _=tick.tick()=>if socket.send(Message::Ping(Vec::new().into())).await.is_err(){break},
                incoming=socket.next()=>match incoming {
                    Some(Ok(Message::Pong(_))) => {}
                    Some(Ok(Message::Ping(_))) =>panic!("outstanding probe was replaced"),
                    Some(Ok(Message::Close(_)))|None|Some(Err(_))=>break,
                    _=>panic!("unexpected data"),
                }
            }
        }
    }).await.expect("unrelated traffic kept the connection alive");
}

#[tokio::test]
async fn a_busy_database_cannot_delay_group_heartbeat_expiry() {
    use std::time::Duration;
    let path = std::env::temp_dir().join(format!("clarity-{}.sqlite3", uuid::Uuid::new_v4()));
    let owner = Identity::new();
    let (server, state) = start_configured(&path, &owner, |config| {
        config.websocket_heartbeat_interval = Duration::from_millis(120);
        config.websocket_heartbeat_timeout = Duration::from_millis(350);
    })
    .await;
    let mut socket = login(&server, &owner).await;
    let db = rusqlite::Connection::open(&path).unwrap();
    db.execute_batch("BEGIN IMMEDIATE").unwrap();
    let ping = tokio::time::timeout(Duration::from_secs(2), socket.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert!(matches!(ping, Message::Ping(_)));
    socket
        .send(Message::Pong(b"wrong".to_vec().into()))
        .await
        .unwrap();
    send(
        &mut socket,
        serde_json::to_value(GroupRequest {
            acting_for: None,
            request_id: 1,
            command: Cmd::List,
        })
        .unwrap(),
    )
    .await;
    let response = tokio::time::timeout(Duration::from_millis(1300), socket.next()).await;
    db.execute_batch("ROLLBACK").unwrap();
    drop(db);
    drop(server);
    state.shutdown_presence().await;
    std::fs::remove_file(path).unwrap();
    assert!(
        matches!(
            response,
            Ok(None | Some(Err(_)) | Some(Ok(Message::Close(_))))
        ),
        "queued work kept a dead session alive"
    );
}

#[tokio::test]
async fn a_personal_block_hides_existing_sessions_and_survives_group_deletion_and_restart() {
    let db = std::env::temp_dir().join(format!("clarity-{}.sqlite3", uuid::Uuid::new_v4()));
    let owner = Identity::new();
    let friend = Identity::new();
    let (server, state) = start(&db, &owner).await;
    let mut groups = login(&server, &owner).await;
    run(
        &mut groups,
        Cmd::Create {
            name: "Team".into(),
        },
    )
    .await
    .unwrap();
    let group_id = list(&mut groups).await.remove(0).id;
    let mut a = connect_presence(&server).await;
    let mut b = connect_presence(&server).await;
    handshake(&mut a, &owner, &server).await;
    handshake(&mut b, &friend, &server).await;
    subscribe(&mut a, vec![friend.code()]).await;
    subscribe(&mut b, vec![owner.code()]).await;
    wait_presence(&mut a, |f| f.online).await;
    wait_presence(&mut b, |f| f.online).await;
    let expected = GroupReply::Blocks {
        codes: vec![friend.code()],
        names: Some(vec![]),
    };
    assert_eq!(
        run(
            &mut groups,
            Cmd::Block {
                code: friend.code()
            }
        )
        .await
        .unwrap(),
        expected
    );
    for socket in [&mut a, &mut b] {
        loop {
            if let PresenceServerMessage::Snapshot { friends, .. } = recv(socket).await {
                assert!(friends.is_empty());
                break;
            }
        }
    }
    run(&mut groups, Cmd::Delete { group_id }).await.unwrap();
    state.lifecycle.stop();
    state.shutdown_presence().await;
    drop((server, state, a, b, groups));

    let (server, state) = start(&db, &owner).await;
    let mut groups = login(&server, &owner).await;
    assert_eq!(run(&mut groups, Cmd::ListBlocks).await.unwrap(), expected);
    let mut a = connect_presence(&server).await;
    let mut b = connect_presence(&server).await;
    handshake(&mut a, &owner, &server).await;
    handshake(&mut b, &friend, &server).await;
    subscribe(&mut a, vec![friend.code()]).await;
    assert!(wait_requests(&mut a).await.is_empty());
    subscribe(&mut b, vec![owner.code()]).await;
    assert!(
        matches!(recv(&mut b).await, PresenceServerMessage::Snapshot {friends, ..} if friends.is_empty())
    );
    run(
        &mut groups,
        Cmd::Unblock {
            code: friend.code(),
        },
    )
    .await
    .unwrap();
    wait_presence(&mut a, |f| f.online).await;
    wait_presence(&mut b, |f| f.online).await;
    state.lifecycle.stop();
    state.shutdown_presence().await;
    std::fs::remove_file(db).unwrap();
}

#[tokio::test]
async fn presence_proof_cannot_open_groups() {
    let owner = Identity::new();
    let (server, state) = start(":memory:".as_ref(), &owner).await;
    let mut wrong = hello(&server, &owner, clarity_protocol::IDENTITY_CONTEXT_PRESENCE).await;
    let next = tokio::time::timeout(std::time::Duration::from_secs(2), wrong.next())
        .await
        .unwrap();
    assert!(matches!(next, None | Some(Err(_) | Ok(Message::Close(_)))));
    state.shutdown_presence().await;
}

#[tokio::test]
async fn device_grants_survive_restart_but_revocation_stops_open_and_new_connections() {
    let db = std::env::temp_dir().join(format!("clarity-{}.sqlite3", uuid::Uuid::new_v4()));
    let owner = Identity::new();
    let laptop = Identity::new();
    let acting_for = Some(owner.public_key_b64());
    let (server, state) = start(&db, &owner).await;
    let mut primary = login(&server, &owner).await;
    let mut secondary = login(&server, &laptop).await;
    run(
        &mut primary,
        Cmd::Create {
            name: "Team".into(),
        },
    )
    .await
    .unwrap();
    let before = unnumbered(run(&mut primary, Cmd::List).await.unwrap());
    assert_eq!(
        run_as(&mut secondary, Cmd::List, acting_for.clone()).await,
        Err(GroupError::Forbidden)
    );
    run(
        &mut primary,
        Cmd::LinkDevice {
            public_key: laptop.public_key_b64(),
        },
    )
    .await
    .unwrap();
    let linked = run_as(&mut secondary, Cmd::List, acting_for.clone()).await;
    assert_eq!(unnumbered(linked.unwrap()), before);
    assert!(list(&mut secondary).await.is_empty());
    state.lifecycle.stop();
    state.shutdown_presence().await;
    drop((server, state, primary, secondary));

    let (server, state) = start(&db, &owner).await;
    let mut primary = login(&server, &owner).await;
    let mut secondary = login(&server, &laptop).await;
    let linked = run_as(&mut secondary, Cmd::List, acting_for.clone()).await;
    assert_eq!(unnumbered(linked.unwrap()), before);
    assert_eq!(
        run_as(&mut secondary, Cmd::ListDevices, acting_for.clone()).await,
        Err(GroupError::Forbidden)
    );
    let group_id = list(&mut primary).await.remove(0).id;
    run(
        &mut primary,
        Cmd::RevokeDevice {
            public_key: laptop.public_key_b64(),
        },
    )
    .await
    .unwrap();
    assert_eq!(
        run_as(&mut secondary, Cmd::Delete { group_id }, acting_for.clone()).await,
        Err(GroupError::Forbidden)
    );
    assert_eq!(
        run_as(&mut login(&server, &laptop).await, Cmd::List, acting_for).await,
        Err(GroupError::Forbidden)
    );
    let after = run(&mut primary, Cmd::List).await.unwrap();
    assert_eq!(unnumbered(after), before);
    state.lifecycle.stop();
    state.shutdown_presence().await;
    std::fs::remove_file(db).unwrap();
}

#[tokio::test]
async fn restart_preserves_membership_and_live_socket_loses_access_after_ban() {
    let path = std::env::temp_dir().join(format!("clarity-{}.sqlite3", uuid::Uuid::new_v4()));
    let owner = Identity::new();
    let member = Identity::new();
    let (server, state) = start(&path, &owner).await;
    let mut a = login(&server, &owner).await;
    let mut b = login(&server, &member).await;
    let create = Cmd::Create {
        name: "Friends".into(),
    };
    assert_eq!(
        run(&mut b, create.clone()).await,
        Err(GroupError::Forbidden)
    );
    run(&mut a, create).await.unwrap();
    let group_id = list(&mut a).await.remove(0).id;
    assert!(list(&mut b).await.is_empty());
    let GroupReply::InviteCreated { token, .. } = run(
        &mut a,
        Cmd::CreateInvite {
            group_id: group_id.clone(),
            ttl_seconds: 300,
        },
    )
    .await
    .unwrap() else {
        panic!()
    };
    run(&mut b, Cmd::Redeem { token }).await.unwrap();
    let before = list(&mut b).await;
    assert_eq!(before[0].channels.len(), 2);
    let channel_id = before[0]
        .channels
        .iter()
        .find(|c| c.kind == clarity_protocol::ChannelKind::Text)
        .unwrap()
        .id
        .clone();
    let linked = Identity::new();
    run(
        &mut b,
        Cmd::LinkDevice {
            public_key: linked.public_key_b64(),
        },
    )
    .await
    .unwrap();
    drop(b);
    let post = Cmd::PostMessage {
        reply_to: None,
        group_id: group_id.clone(),
        channel_id: channel_id.clone(),
        body: "offline delivery".into(),
        nonce: uuid::Uuid::new_v4().to_string(),
    };
    let sent = unnumbered(run(&mut a, post.clone()).await.unwrap());
    state.lifecycle.stop();
    state.shutdown_presence().await;
    drop((a, server, state));

    let (server, state) = start(&path, &owner).await;
    let mut a = login(&server, &owner).await;
    let mut b = login(&server, &member).await;
    let mut expected = before.clone();
    expected[0]
        .channels
        .iter_mut()
        .find(|c| c.id == channel_id)
        .unwrap()
        .unread = Some(1);
    assert_eq!(
        unnumbered(run(&mut b, Cmd::List).await.unwrap()),
        unnumbered(GroupReply::Snapshot { groups: expected })
    );
    assert_eq!(unnumbered(run(&mut a, post).await.unwrap()), sent);
    let history = Cmd::History {
        group_id: group_id.clone(),
        channel_id: channel_id.clone(),
        before: None,
    };
    let received = unnumbered(run(&mut b, history.clone()).await.unwrap());
    let mut c = login(&server, &linked).await;
    assert_eq!(
        run_as(&mut c, history.clone(), Some(member.public_key_b64()))
            .await
            .unwrap(),
        received
    );
    let GroupReply::Messages {
        messages,
        ack: None,
        ..
    } = received
    else {
        panic!()
    };
    assert_eq!(messages.len(), 1);
    assert_eq!(messages[0].body, "offline delivery");
    assert_eq!(messages[0].author, owner.code());
    assert_eq!(messages[0].unread, Some(true));
    let mark = Cmd::MarkRead {
        group_id: group_id.clone(),
        channel_id,
        through: messages[0].id.clone(),
    };
    run_as(&mut c, mark.clone(), Some(member.public_key_b64()))
        .await
        .unwrap();
    assert_eq!(
        unnumbered(run(&mut b, Cmd::List).await.unwrap()),
        unnumbered(GroupReply::Snapshot { groups: before })
    );
    assert!(
        matches!(run(&mut b,history.clone()).await.unwrap(),GroupReply::Messages{messages,..} if messages[0].unread==Some(false))
    );
    run(
        &mut a,
        Cmd::Ban {
            group_id,
            code: member.code(),
        },
    )
    .await
    .unwrap();
    assert!(list(&mut b).await.is_empty());
    assert_eq!(run(&mut b, mark).await, Err(GroupError::Forbidden));
    assert_eq!(
        run(&mut b, history.clone()).await,
        Err(GroupError::Forbidden)
    );
    assert_eq!(
        run_as(&mut c, history, Some(member.public_key_b64())).await,
        Err(GroupError::Forbidden)
    );
    assert!(list(&mut login(&server, &member).await).await.is_empty());
    state.lifecycle.stop();
    state.shutdown_presence().await;
    std::fs::remove_file(path).unwrap();
}

#[tokio::test]
async fn legacy_group_sockets_keep_working_after_dm_retirement() {
    let owner = Identity::new();
    let peer = Identity::new();
    let (server, state) = start(":memory:".as_ref(), &owner).await;
    let mut a = login(&server, &owner).await;
    let mut b = login(&server, &peer).await;
    run(
        &mut a,
        Cmd::Create {
            name: "Friends".into(),
        },
    )
    .await
    .unwrap();
    let group_id = list(&mut a).await[0].id.clone();
    let GroupReply::InviteCreated { token, .. } = run(
        &mut a,
        Cmd::CreateInvite {
            group_id: group_id.clone(),
            ttl_seconds: 60,
        },
    )
    .await
    .unwrap() else {
        panic!()
    };
    run(&mut b, Cmd::Redeem { token }).await.unwrap();
    run(
        &mut a,
        Cmd::RequestDirect {
            group_id: group_id.clone(),
            code: peer.code(),
        },
    )
    .await
    .unwrap();
    let id = list(&mut b).await[1].id.clone();
    run(&mut b, Cmd::AcceptDirect { id: id.clone() })
        .await
        .unwrap();
    assert_eq!(list(&mut a).await.len(), 2);
    run(&mut b, Cmd::EndDirect { id: id.clone() })
        .await
        .unwrap();
    let legacy = list(&mut a).await;
    assert_eq!(legacy.len(), 1);
    assert_eq!(legacy[0].id, group_id);
    let GroupReply::InviteCreated { groups, .. } = run(
        &mut a,
        Cmd::CreateInvite {
            group_id,
            ttl_seconds: 60,
        },
    )
    .await
    .unwrap() else {
        panic!()
    };
    assert_eq!(groups.len(), 1);
    let mut recent =
        hello_with_query(&server, &owner, IDENTITY_CONTEXT_GROUPS, "?archives=1").await;
    assert!(matches!(
        recv(&mut recent).await,
        PresenceServerMessage::Ready { .. }
    ));
    let current = list(&mut recent).await;
    assert_eq!(current.len(), 2);
    assert_eq!(current[1].id, id);
    assert!(matches!(
        current[1].direct.as_ref().unwrap().state,
        clarity_protocol::DirectState::Archived
    ));
    state.lifecycle.stop();
    state.shutdown_presence().await;
}
