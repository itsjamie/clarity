use super::*;
use clarity_protocol::{
    GroupCommand as Cmd, GroupError, GroupReply, GroupRequest, GroupResponse, GroupResult,
    GroupSnapshot, IDENTITY_CONTEXT_GROUPS,
};

async fn start(path: &std::path::Path, creator: &Identity) -> (TestServer, AppState) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let state = AppState::new(test_config(address))
        .with_groups(
            path,
            creator.key_pair.public_key().as_ref().try_into().unwrap(),
        )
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
    let mut request = format!("ws://{}/api/v1/groups", server.host())
        .into_client_request()
        .unwrap();
    request
        .headers_mut()
        .insert("origin", server.base_url.parse().unwrap());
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
    let frame = tokio::time::timeout(std::time::Duration::from_secs(3), socket.next())
        .await
        .unwrap()
        .unwrap()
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
    let before = run(&mut primary, Cmd::List).await.unwrap();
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
    assert_eq!(
        run_as(&mut secondary, Cmd::List, acting_for.clone())
            .await
            .unwrap(),
        before
    );
    assert!(list(&mut secondary).await.is_empty());
    state.lifecycle.stop();
    state.shutdown_presence().await;
    drop((server, state, primary, secondary));

    let (server, state) = start(&db, &owner).await;
    let mut primary = login(&server, &owner).await;
    let mut secondary = login(&server, &laptop).await;
    assert_eq!(
        run_as(&mut secondary, Cmd::List, acting_for.clone())
            .await
            .unwrap(),
        before
    );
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
    assert_eq!(run(&mut primary, Cmd::List).await.unwrap(), before);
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
    state.lifecycle.stop();
    state.shutdown_presence().await;
    drop((a, b, server, state));

    let (server, state) = start(&path, &owner).await;
    let mut a = login(&server, &owner).await;
    let mut b = login(&server, &member).await;
    assert_eq!(list(&mut b).await, before);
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
    assert!(list(&mut login(&server, &member).await).await.is_empty());
    state.lifecycle.stop();
    state.shutdown_presence().await;
    std::fs::remove_file(path).unwrap();
}
