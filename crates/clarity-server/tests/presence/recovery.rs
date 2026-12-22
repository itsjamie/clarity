//! Exercise the operator CLI against a live WAL database, then authenticate
//! again against a separate server that only has the restored snapshot.
use super::*;
use std::{fs, path::Path, process::Command};

async fn invite(owner: &mut ClientWebSocket, group: &str) -> String {
    let GroupReply::InviteCreated { token, .. } = run(
        owner,
        Cmd::CreateInvite {
            group_id: group.into(),
            ttl_seconds: 300,
        },
    )
    .await
    .unwrap() else {
        panic!("missing invitation")
    };
    token
}

fn backup(live: &Path, archive: &Path) -> String {
    let backup = Command::new(env!("CARGO_BIN_EXE_clarity-server"))
        .arg("--groups-backup")
        .arg(live)
        .arg(archive)
        .output()
        .unwrap();
    assert!(backup.status.success(), "live backup failed");
    String::from_utf8(backup.stdout).unwrap().trim().to_owned()
}

fn restore(archive: &Path, fresh: &Path, digest: &str) {
    let cli = || Command::new(env!("CARGO_BIN_EXE_clarity-server"));
    let result = cli()
        .arg("--groups-restore-retire-codes")
        .arg(archive)
        .arg(fresh)
        .arg(digest)
        .output()
        .unwrap();
    assert!(result.status.success(), "restore failed");
    let output = std::str::from_utf8(&result.stdout).unwrap().trim();
    for (path, hash) in [(archive, digest), (fresh, output)] {
        let check = cli()
            .arg("--groups-verify")
            .arg(path)
            .arg(hash)
            .output()
            .unwrap();
        assert!(check.status.success(), "verification failed");
        assert_eq!(std::str::from_utf8(&check.stdout).unwrap().trim(), hash);
    }
}

async fn recovery(owner: &mut ClientWebSocket) -> Cmd {
    let GroupReply::RecoveryIssued { token } = run(owner, Cmd::IssueRecovery).await.unwrap() else {
        panic!("missing recovery code")
    };
    Cmd::Recover { token }
}

#[tokio::test]
async fn restore_retires_spent_codes_and_accepts_only_fresh_ones() {
    let root = std::env::temp_dir().join(format!("clarity-codes-{}", uuid::Uuid::new_v4()));
    fs::create_dir(&root).unwrap();
    let live = root.join("live.db");
    let archive = root.join("snapshot.db");
    let fresh = root.join("restored.db");
    let [owner, guest, replacement] = std::array::from_fn(|_| Identity::new());
    let (server, state) = start(&live, &owner).await;
    let mut admin = login(&server, &owner).await;
    run(
        &mut admin,
        Cmd::Create {
            name: "Friends".into(),
        },
    )
    .await
    .unwrap();
    let group = list(&mut admin).await.remove(0).id;
    let join = Cmd::Redeem {
        token: invite(&mut admin, &group).await,
    };
    let recover = recovery(&mut admin).await;
    let digest = backup(&live, &archive);
    run(&mut login(&server, &guest).await, join.clone())
        .await
        .unwrap();
    run(&mut login(&server, &replacement).await, recover.clone())
        .await
        .unwrap();
    state.lifecycle.stop();
    state.shutdown_presence().await;
    drop((server, state, admin));

    restore(&archive, &fresh, &digest);
    let (server, state) = start(&fresh, &owner).await;
    let mut visitor = login(&server, &guest).await;
    let mut device = login(&server, &replacement).await;
    assert_eq!(
        run(&mut visitor, join).await,
        Err(GroupError::InvalidInvite)
    );
    assert_eq!(run(&mut device, recover).await, Err(GroupError::Forbidden));
    let mut admin = login(&server, &owner).await;
    assert!(list(&mut admin).await[0].invites.is_empty());
    let token = invite(&mut admin, &group).await;
    run(&mut visitor, Cmd::Redeem { token }).await.unwrap();
    let reply = run(&mut device, recovery(&mut admin).await).await.unwrap();
    assert!(
        matches!(reply, GroupReply::Recovered { public_key } if public_key == owner.public_key_b64())
    );
    state.lifecycle.stop();
    state.shutdown_presence().await;
    drop((server, state, admin, visitor, device));
    fs::remove_dir_all(root).unwrap();
}

fn search(fetch: &FileRequest) -> Cmd {
    Cmd::SearchMessages {
        group_id: fetch.group_id.clone(),
        channel_id: fetch.channel_id.clone(),
        query: "Friday".into(),
        before: None,
    }
}

async fn check_download(server: &TestServer, who: &Identity, fetch: &FileRequest, bytes: &Message) {
    let mut download = open(server, who, fetch).await;
    assert!(
        matches!(reply(&mut download).await, FileResponse::Content { name, .. } if name == "plans.txt")
    );
    assert_eq!(&frame(&mut download).await, bytes);
}

async fn denied(server: &TestServer, who: &Identity, history: &Cmd, fetch: &FileRequest) {
    let mut socket = login(server, who).await;
    assert!(list(&mut socket).await.is_empty());
    assert_eq!(
        run(&mut socket, history.clone()).await,
        Err(GroupError::Forbidden)
    );
    assert_eq!(
        run(&mut socket, search(fetch)).await,
        Err(GroupError::Forbidden)
    );
    let mut download = open(server, who, fetch).await;
    assert!(matches!(
        reply(&mut download).await,
        FileResponse::Error {
            error: GroupError::Forbidden
        }
    ));
}

#[tokio::test]
async fn restored_access_preserves_bans_and_requires_replaying_later_removals() {
    let root = std::env::temp_dir().join(format!("clarity-recovery-{}", uuid::Uuid::new_v4()));
    fs::create_dir(&root).unwrap();
    let live = root.join("live.db");
    let fresh = root.join("restored.db");
    let [owner, moderator, banned, removed] = std::array::from_fn(|_| Identity::new());
    let (server, state) = start(&live, &owner).await;
    let mut admin = login(&server, &owner).await;
    run(
        &mut admin,
        Cmd::Create {
            name: "Friends".into(),
        },
    )
    .await
    .unwrap();
    let group = list(&mut admin).await.remove(0);
    let group_id = group.id;
    let channel_id = group
        .channels
        .into_iter()
        .find(|c| c.kind == clarity_protocol::ChannelKind::Text)
        .unwrap()
        .id;
    for who in [&moderator, &banned, &removed] {
        let token = invite(&mut admin, &group_id).await;
        run(&mut login(&server, who).await, Cmd::Redeem { token })
            .await
            .unwrap();
    }
    run(
        &mut admin,
        Cmd::SetRole {
            group_id: group_id.clone(),
            code: moderator.code(),
            role: clarity_protocol::GroupRole::Moderator,
        },
    )
    .await
    .unwrap();
    let ban = |who: &Identity| Cmd::Ban {
        group_id: group_id.clone(),
        code: who.code(),
    };
    run(&mut admin, ban(&banned)).await.unwrap();
    let payload = b"Meet at eight";
    let upload = FileRequest {
        group_id: group_id.clone(),
        channel_id: channel_id.clone(),
        acting_for: None,
        action: FileAction::Upload {
            name: "plans.txt".into(),
            body: "Friday".into(),
            size: payload.len() as u32,
            nonce: uuid::Uuid::new_v4().to_string(),
        },
    };
    let mut sender = open(&server, &owner, &upload).await;
    assert!(matches!(reply(&mut sender).await, FileResponse::Ready));
    let bytes = Message::Binary(payload.to_vec().into());
    sender.send(bytes.clone()).await.unwrap();
    assert!(matches!(
        reply(&mut sender).await,
        FileResponse::Stored { .. }
    ));
    let history = Cmd::History {
        group_id: group_id.clone(),
        channel_id,
        before: None,
    };
    let mut reader = login(&server, &moderator).await;
    let before = run(&mut reader, history.clone()).await.unwrap();
    let GroupReply::Messages { messages, .. } = &before else {
        panic!("missing history")
    };
    assert_eq!(messages.len(), 1);
    assert_eq!(messages[0].body, "Friday");
    let fetch = FileRequest {
        action: FileAction::Fetch {
            message_id: messages[0].id.clone(),
            preview: false,
        },
        ..upload
    };
    let archive = root.join("snapshot.db");
    let digest = backup(&live, &archive);
    run(&mut admin, ban(&removed)).await.unwrap();
    denied(&server, &removed, &history, &fetch).await;
    state.lifecycle.stop();
    state.shutdown_presence().await;
    drop((server, state, admin, reader, sender));

    restore(&archive, &fresh, &digest);
    let (server, state) = start(&fresh, &owner).await;
    let mut admin = login(&server, &owner).await;
    let mut manager = login(&server, &moderator).await;
    assert_eq!(run(&mut manager, history.clone()).await.unwrap(), before);
    assert_eq!(run(&mut manager, search(&fetch)).await.unwrap(), before);
    check_download(&server, &moderator, &fetch, &bytes).await;
    let rename = Cmd::Rename {
        group_id: group_id.clone(),
        name: "Recovered".into(),
    };
    assert_eq!(
        run(&mut manager, rename.clone()).await,
        Err(GroupError::Forbidden)
    );
    run(&mut admin, rename).await.unwrap();
    denied(&server, &banned, &history, &fetch).await;
    let token = invite(&mut manager, &group_id).await;
    assert_eq!(
        run(&mut login(&server, &banned).await, Cmd::Redeem { token }).await,
        Err(GroupError::Forbidden)
    );

    // Recovery stays isolated until the operator replays post-snapshot bans.
    let mut stale = login(&server, &removed).await;
    assert!(run(&mut stale, history.clone()).await.is_ok());
    check_download(&server, &removed, &fetch, &bytes).await;
    assert_eq!(
        run(&mut stale, ban(&moderator)).await,
        Err(GroupError::Forbidden)
    );
    run(&mut manager, ban(&removed)).await.unwrap();
    assert_eq!(
        run(&mut stale, history.clone()).await,
        Err(GroupError::Forbidden)
    );
    denied(&server, &removed, &history, &fetch).await;
    state.lifecycle.stop();
    state.shutdown_presence().await;
    drop((server, state, admin, manager, stale));

    let (server, state) = start(&fresh, &owner).await;
    for who in [&banned, &removed] {
        denied(&server, who, &history, &fetch).await;
    }
    check_download(&server, &moderator, &fetch, &bytes).await;
    state.lifecycle.stop();
    state.shutdown_presence().await;
    drop((server, state));
    fs::remove_dir_all(root).unwrap();
}
