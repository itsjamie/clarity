//! Shared names over real sockets. The store tests cover who may see one.
use super::*;

fn called(name: &str) -> Cmd {
    Cmd::SetProfile { name: name.into() }
}

fn name_of(groups: &[GroupSnapshot], who: &Identity) -> Option<String> {
    let member = groups[0].members.iter().find(|m| m.code == who.code());
    member.unwrap().name.clone()
}

/// The next frame, skipping keepalives. `None` once the server hung up.
pub(super) async fn next_text(socket: &mut ClientWebSocket) -> Option<String> {
    loop {
        let wait = std::time::Duration::from_secs(5);
        match tokio::time::timeout(wait, socket.next()).await.unwrap() {
            Some(Ok(Message::Text(text))) => return Some(text.to_string()),
            Some(Ok(Message::Ping(_) | Message::Pong(_))) => {}
            None | Some(Err(_) | Ok(_)) => return None,
        }
    }
}

pub(super) async fn pushed(socket: &mut ClientWebSocket) -> Vec<GroupSnapshot> {
    let text = next_text(socket).await.expect("socket open");
    let response: GroupResponse = serde_json::from_str(&text).unwrap();
    assert_eq!(response.request_id, 0);
    let GroupResult::Ok {
        reply: GroupReply::Snapshot { groups },
    } = response.result
    else {
        panic!("expected a pushed snapshot")
    };
    groups
}

#[tokio::test]
async fn a_new_name_reaches_a_watching_member_without_a_request() {
    let owner = Identity::new();
    let friend = Identity::new();
    let (server, state) = start(":memory:".as_ref(), &owner).await;
    let mut commands = login(&server, &owner).await;
    let mut other = login(&server, &friend).await;
    let create = Cmd::Create {
        name: "Friends".into(),
    };
    run(&mut commands, create).await.unwrap();
    let invite = Cmd::CreateInvite {
        group_id: list(&mut commands).await[0].id.clone(),
        ttl_seconds: 60,
    };
    let GroupReply::InviteCreated { token, .. } = run(&mut commands, invite).await.unwrap() else {
        panic!()
    };
    run(&mut other, Cmd::Redeem { token }).await.unwrap();
    let mut watching = hello_with_query(
        &server,
        &owner,
        IDENTITY_CONTEXT_GROUPS,
        "?watch=roster&archives=1",
    )
    .await;
    assert!(matches!(
        recv(&mut watching).await,
        PresenceServerMessage::Ready { .. }
    ));
    let before = list(&mut watching).await;
    assert_eq!(name_of(&before, &friend).as_deref(), Some(""));
    for name in ["Mara", "Mara Q", ""] {
        // Setting the same name again must not wake anyone.
        run(&mut other, called(name)).await.unwrap();
        run(&mut other, called(name)).await.unwrap();
        let groups = pushed(&mut watching).await;
        assert_eq!(name_of(&groups, &friend).as_deref(), Some(name));
    }
    let quiet = std::time::Duration::from_millis(1500);
    let extra = tokio::time::timeout(quiet, next_text(&mut watching)).await;
    assert!(extra.is_err(), "an unchanged roster was pushed");
    state.lifecycle.stop();
    state.shutdown_presence().await;
}

#[tokio::test]
async fn a_change_reaches_a_follower_at_once_and_a_rush_in_few_lists() {
    use std::time::{Duration, Instant};
    let owner = Identity::new();
    let (server, state) = start(":memory:".as_ref(), &owner).await;
    let mut commands = login(&server, &owner).await;
    let create = Cmd::Create {
        name: "Friends".into(),
    };
    run(&mut commands, create).await.unwrap();
    let query = "?watch=roster&archives=1";
    let mut watching = hello_with_query(&server, &owner, IDENTITY_CONTEXT_GROUPS, query).await;
    assert!(matches!(
        recv(&mut watching).await,
        PresenceServerMessage::Ready { .. }
    ));
    list(&mut watching).await;
    let mut waits = vec![];
    for name in ["One", "Two", "Three", "Four", "Five", "Six", "Seven"] {
        tokio::time::sleep(Duration::from_millis(310)).await;
        run(&mut commands, called(name)).await.unwrap();
        let said = Instant::now();
        let groups = pushed(&mut watching).await;
        assert_eq!(name_of(&groups, &owner).as_deref(), Some(name));
        waits.push(said.elapsed());
    }
    waits.sort();
    assert!(waits[3] < Duration::from_millis(100), "{waits:?}");

    let started = Instant::now();
    for number in 1..=30 {
        let name = format!("Name {number}");
        run(&mut commands, called(&name)).await.unwrap();
    }
    let mut lists = 1;
    while name_of(&pushed(&mut watching).await, &owner).as_deref() != Some("Name 30") {
        lists += 1;
    }
    let most = 2 + started.elapsed().as_millis() / 250;
    assert!(lists <= most, "{lists} lists, not {most}");
    eprintln!(
        "waits {waits:?}, then {lists} lists for 30 changes in {:?}",
        started.elapsed()
    );
    state.lifecycle.stop();
    state.shutdown_presence().await;
}

/// Why clients look for a member name before they send SetProfile: a server
/// that is older than a command hangs up instead of answering it.
#[tokio::test]
async fn a_command_the_server_does_not_know_closes_the_socket_without_a_reply() {
    let owner = Identity::new();
    let (server, state) = start(":memory:".as_ref(), &owner).await;
    let mut socket = login(&server, &owner).await;
    let later = serde_json::json!({
        "requestId": 7, "command": {"type":"addedInALaterRelease", "name":"Mara"}
    });
    send(&mut socket, later).await;
    assert_eq!(next_text(&mut socket).await, None);
    // Only that socket ends. The account can connect again.
    let mut again = login(&server, &owner).await;
    assert!(list(&mut again).await.is_empty());
    state.lifecycle.stop();
    state.shutdown_presence().await;
}

#[tokio::test]
async fn renames_count_against_the_group_limit_and_stay_out_of_metrics() {
    use tower::ServiceExt;
    let owner = Identity::new();
    let (server, state) = start_configured(":memory:".as_ref(), &owner, |config| {
        config.signal_rate_limit = 4;
    })
    .await;
    let mut socket = login(&server, &owner).await;
    let create = Cmd::Create {
        name: "Friends".into(),
    };
    run(&mut socket, create).await.unwrap();
    for name in ["Mara", "Zebediah"] {
        run(&mut socket, called(name)).await.unwrap();
    }
    assert_eq!(
        run(&mut socket, called("a\u{202e}b")).await,
        Err(GroupError::Invalid)
    );
    assert_eq!(
        run(&mut socket, called("One more")).await,
        Err(GroupError::RateLimited)
    );
    let mut fresh = login(&server, &owner).await;
    let groups = list(&mut fresh).await;
    assert_eq!(name_of(&groups, &owner).as_deref(), Some("Zebediah"));
    let response = clarity_server::metrics::router(state.clone())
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
    assert!(text.contains("clarity_group_rate_limited_total 1"));
    assert!(!text.contains("Zebediah") && !text.contains("Mara"));
    state.lifecycle.stop();
    state.shutdown_presence().await;
}
