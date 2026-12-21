use super::*;
use std::{collections::BTreeSet, time::Instant};

#[tokio::test]
async fn fifteen_writers_retain_every_acknowledged_message_once_after_restart() {
    const USERS: usize = 15;
    const POSTS: usize = 10;
    let path = std::env::temp_dir().join(format!("clarity-{}.sqlite3", uuid::Uuid::new_v4()));
    let identities: Vec<_> = (0..USERS).map(|_| Identity::new()).collect();
    let owner = &identities[0];
    let (server, state) =
        start_configured(&path, owner, |config| config.signal_rate_limit = 240).await;
    let mut admin = login(&server, owner).await;
    run(
        &mut admin,
        Cmd::Create {
            name: "Load".into(),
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
    let mut clients = vec![admin];
    for member in &identities[1..] {
        let GroupReply::InviteCreated { token, .. } = run(
            &mut clients[0],
            Cmd::CreateInvite {
                group_id: group_id.clone(),
                ttl_seconds: 300,
            },
        )
        .await
        .unwrap() else {
            panic!()
        };
        let mut socket = login(&server, member).await;
        run(&mut socket, Cmd::Redeem { token }).await.unwrap();
        clients.push(socket);
    }
    let started = Instant::now();
    let mut times = Vec::new();
    let mut expected = BTreeSet::new();
    let mut replay = Vec::new();
    for round in 0..POSTS {
        let batch = clients.iter_mut().enumerate().map(|(index, socket)| {
            let body = format!("post {index} {round}");
            let nonce = uuid::Uuid::new_v4().to_string();
            let command = Cmd::PostMessage {
                group_id: group_id.clone(),
                channel_id: channel_id.clone(),
                body: body.clone(),
                nonce: nonce.clone(),
                reply_to: None,
            };
            async move {
                let sent = Instant::now();
                let GroupReply::Messages { ack, messages, .. } =
                    run(socket, command.clone()).await.unwrap()
                else {
                    panic!()
                };
                let latency = sent.elapsed();
                assert_eq!(ack.as_deref(), Some(nonce.as_str()));
                let message = messages.last().unwrap();
                assert_eq!(message.body, body);
                (
                    command,
                    latency,
                    (message.id.clone(), message.author.clone(), body),
                )
            }
        });
        for (i, (command, latency, row)) in futures_util::future::join_all(batch)
            .await
            .into_iter()
            .enumerate()
        {
            assert_eq!(row.1, identities[i].code());
            assert!(expected.insert(row));
            times.push(latency);
            if round == 0 {
                replay.push(command);
            }
        }
    }
    let elapsed = started.elapsed();
    times.sort_unstable();
    eprintln!(
        "{} writes in {elapsed:?}, p50 {:?}, p95 {:?}, max {:?}",
        times.len(),
        times[times.len() / 2],
        times[(times.len() * 95).div_ceil(100) - 1],
        times.last().unwrap()
    );
    drop(clients);
    state.lifecycle.stop();
    state.shutdown_presence().await;
    drop((server, state));

    let (server, state) = start(&path, owner).await;
    for (member, command) in identities.iter().zip(replay) {
        let mut socket = login(&server, member).await;
        run(&mut socket, command).await.unwrap();
    }
    let mut reader = login(&server, identities.last().unwrap()).await;
    let mut before = None;
    loop {
        let GroupReply::Messages {
            messages,
            has_older,
            ..
        } = run(
            &mut reader,
            Cmd::History {
                group_id: group_id.clone(),
                channel_id: channel_id.clone(),
                before,
            },
        )
        .await
        .unwrap()
        else {
            panic!()
        };
        before = Some(messages.first().unwrap().id.clone());
        for m in messages {
            assert!(
                expected.remove(&(m.id, m.author, m.body)),
                "unexpected or duplicated message"
            );
        }
        if !has_older {
            break;
        }
    }
    assert!(expected.is_empty());
    state.lifecycle.stop();
    state.shutdown_presence().await;
    drop((reader, server, state));
    std::fs::remove_file(path).unwrap();
}
