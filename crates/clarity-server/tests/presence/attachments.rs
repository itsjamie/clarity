use super::*;
use clarity_protocol::{FileAction, FileRequest, FileResponse};

#[path = "media.rs"]
mod media;
#[path = "recovery.rs"]
mod recovery;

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
    let mut channels = list(&mut b).await.remove(0).channels;
    let started = channels.remove(0).activity.unwrap();
    let mut abandoned = open(&server, &owner, &upload).await;
    assert!(matches!(reply(&mut abandoned).await, FileResponse::Ready));
    abandoned.send(first.clone()).await.unwrap();
    abandoned.close(None).await.unwrap();
    drop(abandoned);
    assert!(
        matches!(run(&mut a,history.clone()).await.unwrap(),GroupReply::Messages{messages,..} if messages.is_empty())
    );
    // Two stalled uploads use up the owner's share, but not the friend's.
    let mut stalled = Vec::new();
    for _ in 0..2 {
        let mut socket = open(&server, &owner, &upload).await;
        assert!(matches!(reply(&mut socket).await, FileResponse::Ready));
        stalled.push(socket);
    }
    let mut third = open(&server, &owner, &upload).await;
    assert!(matches!(
        reply(&mut third).await,
        FileResponse::Error {
            error: GroupError::LimitReached
        }
    ));
    let mut other = open(&server, &friend, &upload).await;
    assert!(matches!(reply(&mut other).await, FileResponse::Ready));
    drop(other);
    for mut socket in stalled {
        // Any wrong frame ends the upload, and its reply follows the release.
        socket.send(Message::text("stop")).await.unwrap();
        assert!(matches!(
            reply(&mut socket).await,
            FileResponse::Error { .. }
        ));
    }
    let mut live = open(&server, &owner, &upload).await;
    assert!(matches!(reply(&mut live).await, FileResponse::Ready));
    live.send(first.clone()).await.unwrap();
    live.send(last.clone()).await.unwrap();
    assert!(matches!(
        reply(&mut live).await,
        FileResponse::Stored { .. }
    ));
    let GroupReply::Messages {
        messages, activity, ..
    } = run(&mut b, history.clone()).await.unwrap()
    else {
        panic!()
    };
    assert_eq!(messages.len(), 1);
    // The friend's app hears of a file like of any other message.
    assert_eq!(activity, Some(started.wrapping_add(1)));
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

#[cfg(target_os = "linux")]
#[tokio::test]
#[ignore = "requires an isolated 8 MiB tmpfs, see docs/GROUP-RECOVERY.md"]
async fn live_writes_recover_after_enospc() {
    use std::{fs, io::Write, path::Path};
    // Only write to an empty, dedicated mount. Cap even a misconfigured
    // drill at 8 MiB of padding. Never fill the runner's temporary directory.
    let root = Path::new("/clarity-drill");
    let mounts = fs::read_to_string("/proc/self/mounts").unwrap();
    assert!(mounts.lines().any(|line| {
        let mut fields = line.split_whitespace().skip(1);
        fields.next() == Some("/clarity-drill")
            && fields.next() == Some("tmpfs")
            && fields
                .next()
                .unwrap()
                .split(',')
                .any(|item| item == "size=8192k")
    }));
    assert!(fs::read_dir(root).unwrap().next().is_none());
    let path = root.join("groups.db");
    let owner = Identity::new();
    let (server, state) = start(&path, &owner).await;
    let mut chat = login(&server, &owner).await;
    run(&mut chat, Cmd::Create { name: "Lab".into() })
        .await
        .unwrap();
    let group = list(&mut chat).await.remove(0);
    let group_id = group.id;
    let channel_id = group
        .channels
        .into_iter()
        .find(|c| c.kind == clarity_protocol::ChannelKind::Text)
        .unwrap()
        .id;
    let post = |body: &str| Cmd::PostMessage {
        group_id: group_id.clone(),
        channel_id: channel_id.clone(),
        body: body.into(),
        nonce: uuid::Uuid::new_v4().to_string(),
        reply_to: None,
    };
    let history = Cmd::History {
        group_id: group_id.clone(),
        channel_id: channel_id.clone(),
        before: None,
    };
    run(&mut chat, post("retained")).await.unwrap();
    let initial = run(&mut chat, history.clone()).await.unwrap();
    let upload = FileRequest {
        group_id: group_id.clone(),
        channel_id: channel_id.clone(),
        acting_for: None,
        action: FileAction::Upload {
            name: "drill.txt".into(),
            body: "file".into(),
            size: 8192,
            nonce: uuid::Uuid::new_v4().to_string(),
        },
    };
    let chunk = Message::Binary(vec![b'x'; 4096].into());
    let mut transfer = open(&server, &owner, &upload).await;
    assert!(matches!(reply(&mut transfer).await, FileResponse::Ready));
    transfer.send(chunk.clone()).await.unwrap();

    let pad = root.join("padding");
    let mut filler = fs::File::create_new(&pad).unwrap();
    let error = filler.write_all(&vec![0u8; 8 * 1024 * 1024]).unwrap_err();
    assert_eq!(error.kind(), std::io::ErrorKind::StorageFull);
    drop(filler);
    transfer.send(chunk.clone()).await.unwrap();
    assert!(matches!(
        reply(&mut transfer).await,
        FileResponse::Error {
            error: GroupError::Unavailable
        }
    ));
    let retry = post("retry");
    assert_eq!(
        run(&mut chat, retry.clone()).await,
        Err(GroupError::Unavailable)
    );
    fs::remove_file(pad).unwrap();
    assert_eq!(run(&mut chat, history.clone()).await.unwrap(), initial);
    run(&mut chat, retry).await.unwrap();
    let mut second = open(&server, &owner, &upload).await;
    assert!(matches!(reply(&mut second).await, FileResponse::Ready));
    second.send(chunk.clone()).await.unwrap();
    second.send(chunk.clone()).await.unwrap();
    assert!(matches!(
        reply(&mut second).await,
        FileResponse::Stored { .. }
    ));
    state.lifecycle.stop();
    state.shutdown_presence().await;
    drop((state, server, chat, transfer, second));

    let (server, state) = start(&path, &owner).await;
    let mut chat = login(&server, &owner).await;
    let GroupReply::Messages { messages, .. } = run(&mut chat, history).await.unwrap() else {
        panic!()
    };
    assert_eq!(
        messages.iter().map(|m| m.body.as_str()).collect::<Vec<_>>(),
        ["retained", "retry", "file"]
    );
    let fetch = FileRequest {
        action: FileAction::Fetch {
            message_id: messages[2].id.clone(),
            preview: false,
        },
        ..upload
    };
    let mut download = open(&server, &owner, &fetch).await;
    assert!(matches!(
        reply(&mut download).await,
        FileResponse::Content { size: 8192, .. }
    ));
    assert_eq!(frame(&mut download).await, chunk);
    assert_eq!(frame(&mut download).await, chunk);
    state.lifecycle.stop();
    state.shutdown_presence().await;
}
