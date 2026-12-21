use super::*;
use clarity_protocol::{FileAction, FileRequest, FileResponse};

async fn open(server: &TestServer, who: &Identity, request: &FileRequest) -> ClientWebSocket {
    let mut socket = hello_with_query(server, who, IDENTITY_CONTEXT_GROUPS, "?transfer=1").await;
    assert!(matches!(
        recv(&mut socket).await,
        PresenceServerMessage::Ready { .. }
    ));
    send(&mut socket, serde_json::to_value(request).unwrap()).await;
    socket
}

async fn frame(socket: &mut ClientWebSocket) -> Message {
    tokio::time::timeout(std::time::Duration::from_secs(5), socket.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap()
}

async fn reply(socket: &mut ClientWebSocket) -> FileResponse {
    let Message::Text(text) = frame(socket).await else {
        panic!("missing response")
    };
    serde_json::from_str(&text).unwrap()
}

#[tokio::test]
async fn file_socket_commits_only_complete_authorized_uploads_and_checks_each_download() {
    let path = std::env::temp_dir().join(format!("clarity-{}.sqlite3", uuid::Uuid::new_v4()));
    let owner = Identity::new();
    let friend = Identity::new();
    let (server, state) = start(&path, &owner).await;
    let mut a = login(&server, &owner).await;
    let mut b = login(&server, &friend).await;
    run(
        &mut a,
        Cmd::Create {
            name: "Friends".into(),
        },
    )
    .await
    .unwrap();
    let group = list(&mut a).await.remove(0);
    let channel_id = group
        .channels
        .iter()
        .find(|c| c.kind == clarity_protocol::ChannelKind::Text)
        .unwrap()
        .id
        .clone();
    let group_id = group.id;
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
    let upload = FileRequest {
        group_id: group_id.clone(),
        channel_id: channel_id.clone(),
        acting_for: None,
        action: FileAction::Upload {
            name: "plans.txt".into(),
            body: "Weekend".into(),
            size: 4100,
            nonce: uuid::Uuid::new_v4().to_string(),
        },
    };
    let first = Message::Binary(vec![b'x'; 4096].into());
    let last = Message::Binary(vec![b'y'; 4].into());
    let history = Cmd::History {
        group_id: group_id.clone(),
        channel_id: channel_id.clone(),
        before: None,
    };
    let mut abandoned = open(&server, &owner, &upload).await;
    assert!(matches!(reply(&mut abandoned).await, FileResponse::Ready));
    abandoned.send(first.clone()).await.unwrap();
    abandoned.close(None).await.unwrap();
    drop(abandoned);
    assert!(
        matches!(run(&mut a,history.clone()).await.unwrap(),GroupReply::Messages{messages,..} if messages.is_empty())
    );
    let mut live = open(&server, &owner, &upload).await;
    assert!(matches!(reply(&mut live).await, FileResponse::Ready));
    live.send(first.clone()).await.unwrap();
    live.send(last.clone()).await.unwrap();
    assert!(matches!(
        reply(&mut live).await,
        FileResponse::Stored { .. }
    ));
    let GroupReply::Messages { messages, .. } = run(&mut b, history.clone()).await.unwrap() else {
        panic!()
    };
    assert_eq!(messages.len(), 1);
    let fetch = FileRequest {
        action: FileAction::Fetch {
            message_id: messages[0].id.clone(),
            preview: false,
        },
        ..upload.clone()
    };
    let mut download = open(&server, &friend, &fetch).await;
    assert!(matches!(
        reply(&mut download).await,
        FileResponse::Content { size: 4100, .. }
    ));
    assert_eq!(frame(&mut download).await, first);
    assert_eq!(frame(&mut download).await, last);
    let mut revoked = open(&server, &friend, &upload).await;
    assert!(matches!(reply(&mut revoked).await, FileResponse::Ready));
    revoked.send(first).await.unwrap();
    run(
        &mut a,
        Cmd::Kick {
            group_id,
            code: friend.code(),
        },
    )
    .await
    .unwrap();
    revoked.send(last).await.unwrap();
    assert!(matches!(
        reply(&mut revoked).await,
        FileResponse::Error { .. }
    ));
    let mut denied = open(&server, &friend, &fetch).await;
    assert!(matches!(
        reply(&mut denied).await,
        FileResponse::Error { .. }
    ));
    assert!(
        matches!(run(&mut a,history).await.unwrap(),GroupReply::Messages{messages,..} if messages.len()==1)
    );
    state.lifecycle.stop();
    state.shutdown_presence().await;
    std::fs::remove_file(path).unwrap();
}
