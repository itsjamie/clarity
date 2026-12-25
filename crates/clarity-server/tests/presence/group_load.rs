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
        start_configured(&path, owner, |config| config.group_command_rate_limit = 240).await;
    let (mut clients, group_id, channel_id) = enroll(&server, &identities).await;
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

pub(super) async fn enroll(
    server: &TestServer,
    identities: &[Identity],
) -> (Vec<ClientWebSocket>, String, String) {
    let owner = &identities[0];
    let mut admin = login(server, owner).await;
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
        let mut socket = login(server, member).await;
        run(&mut socket, Cmd::Redeem { token }).await.unwrap();
        clients.push(socket);
    }
    (clients, group_id, channel_id)
}

#[derive(Default)]
struct Stats {
    accepted: Vec<std::time::Duration>,
    limited: usize,
}

impl Stats {
    fn record(
        &mut self,
        start: Instant,
        response: Result<GroupReply, GroupError>,
    ) -> Option<GroupReply> {
        match response {
            Ok(reply) => {
                self.accepted.push(start.elapsed());
                Some(reply)
            }
            Err(GroupError::RateLimited) => {
                self.limited += 1;
                None
            }
            Err(error) => panic!("unexpected failure {error:?}"),
        }
    }
}

#[tokio::test]
#[ignore = "three-minute shared-IP drill, see docs/CAPACITY.md"]
async fn sustained_shared_address() {
    const USERS: usize = 15;
    let limit = std::env::var("CLARITY_TEST_GROUP_RATE")
        .unwrap_or_else(|_| "240".into())
        .parse()
        .unwrap();
    assert!(matches!(limit, 240 | 600));
    let path = std::env::temp_dir().join(format!("clarity-{}.sqlite3", uuid::Uuid::new_v4()));
    let identities: Vec<_> = (0..USERS).map(|_| Identity::new()).collect();
    let (server, state) = start_configured(&path, &identities[0], |c| {
        c.signal_rate_limit = 240;
        c.group_command_rate_limit = limit;
        c.websocket_heartbeat_interval = std::time::Duration::from_secs(15);
    })
    .await;
    let (mut clients, group_id, channel_id) = enroll(&server, &identities).await;
    let history = Cmd::History {
        group_id: group_id.clone(),
        channel_id: channel_id.clone(),
        before: None,
    };
    let mut readers: Vec<_> = (0..USERS).map(|_| Stats::default()).collect();
    let mut writers = Stats::default();
    let mut delivered = 0;
    let mut recovered_posts = 0;
    let start = tokio::time::Instant::now();
    for round in 0..36 {
        tokio::time::sleep_until(start + std::time::Duration::from_secs(round * 5)).await;
        let author = round as usize % USERS;
        let body = format!("round {round}");
        let post = Cmd::PostMessage {
            group_id: group_id.clone(),
            channel_id: channel_id.clone(),
            body: body.clone(),
            nonce: uuid::Uuid::new_v4().to_string(),
            reply_to: None,
        };
        let sent = Instant::now();
        let accepted = writers
            .record(sent, run(&mut clients[author], post).await)
            .is_some();
        if accepted && writers.limited > 0 {
            recovered_posts += 1;
        }
        let visits =
            clients
                .iter_mut()
                .zip(&mut readers)
                .enumerate()
                .map(|(i, (socket, stats))| {
                    let query = history.clone();
                    let body = &body;
                    async move {
                        if round % 6 == 0 {
                            stats.record(Instant::now(), run(socket, Cmd::List).await);
                        }
                        let Some(reply) = stats.record(Instant::now(), run(socket, query).await)
                        else {
                            return 0;
                        };
                        let GroupReply::Messages {
                            group_id,
                            channel_id,
                            messages,
                            ..
                        } = reply
                        else {
                            panic!()
                        };
                        if !accepted {
                            return 0;
                        }
                        let tail = messages.last().unwrap();
                        assert_eq!(&tail.body, body);
                        if i == author {
                            return 0;
                        }
                        let mark = Cmd::MarkRead {
                            group_id,
                            channel_id,
                            through: tail.id.clone(),
                        };
                        stats.record(Instant::now(), run(socket, mark).await);
                        1
                    }
                });
        delivered += futures_util::future::join_all(visits)
            .await
            .iter()
            .sum::<usize>();
        if round % 12 == 11 {
            eprintln!(
                "rounds={} posts={} limited_posts={} deliveries={delivered}",
                round + 1,
                writers.accepted.len(),
                writers.limited
            );
        }
    }
    let limited = writers.limited + readers.iter().map(|r| r.limited).sum::<usize>();
    let mut times: Vec<_> = readers
        .into_iter()
        .flat_map(|r| r.accepted)
        .chain(writers.accepted)
        .collect();
    times.sort_unstable();
    eprintln!(
        "limit={limit} accepted={} limited={limited} p50={:?} p95={:?} max={:?}",
        times.len(),
        times[times.len() / 2],
        times[(times.len() * 95).div_ceil(100) - 1],
        times.last().unwrap()
    );
    if limit == 240 {
        assert!(limited > 0);
        assert!(recovered_posts > 0);
    } else {
        assert_eq!(limited, 0);
        assert_eq!(delivered, 36 * (USERS - 1));
    }
    state.lifecycle.stop();
    state.shutdown_presence().await;
    drop((clients, server, state));
    std::fs::remove_file(path).unwrap();
}
