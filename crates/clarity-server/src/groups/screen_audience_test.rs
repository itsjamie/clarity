use super::*;
use crate::AppConfig;
use axum::extract::{Query, WebSocketUpgrade};
use futures_util::{SinkExt, StreamExt};
use std::time::Duration;
use tokio::{
    net::{TcpListener, TcpStream},
    time::timeout,
};
use tokio_tungstenite::{WebSocketStream, accept_async, client_async, tungstenite::Message};

fn signal(message: In) -> Vec<u8> {
    lk::SignalResponse {
        message: Some(message),
    }
    .encode_to_vec()
}

fn join(room: &str, sid: &str) -> Vec<u8> {
    signal(In::Join(lk::JoinResponse {
        room: Some(lk::Room {
            sid: room.into(),
            ..Default::default()
        }),
        participant: Some(lk::ParticipantInfo {
            sid: sid.into(),
            ..Default::default()
        }),
        ..Default::default()
    }))
}

fn publish(id: &str, source: lk::TrackSource) -> Vec<u8> {
    signal(In::TrackPublished(lk::TrackPublishedResponse {
        track: Some(lk::TrackInfo {
            sid: id.into(),
            source: source as i32,
            r#type: lk::TrackType::Video as i32,
            ..Default::default()
        }),
        ..Default::default()
    }))
}

fn watch(video: &str, subscribe: bool, grouped: bool) -> Vec<u8> {
    let mut change = lk::UpdateSubscription {
        subscribe,
        ..Default::default()
    };
    if grouped {
        change.participant_tracks.push(lk::ParticipantTracks {
            participant_sid: "not-the-watcher".into(),
            track_sids: vec![video.into()],
        });
    } else {
        change.track_sids.push(video.into());
    }
    lk::SignalRequest {
        message: Some(Out::Subscription(change)),
    }
    .encode_to_vec()
}

#[test]
fn one_publication_only_changes_for_its_own_video() {
    let mut p = Publication::Idle;
    assert!(!p.publish(String::new()));
    assert!(!p.watch("a", true, |_| true));
    assert!(p.publish("old".into()));
    assert!(!p.publish("old".into()));
    assert!(p.watch("b", true, |_| true));
    assert!(p.watch("a", true, |_| true));
    assert!(!p.watch("a", true, |_| true));
    assert!(!p.watch("a", false, |id| id == "audio"));
    let Publication::Publishing(screen) = &p else {
        panic!()
    };
    assert_eq!(screen.viewers, ["a", "b"]);
    assert!(p.watch("a", false, |_| true));
    assert!(!p.watch("a", false, |_| true));
    assert!(p.publish("next".into()));
    assert!(!p.retire("old"));
    let Publication::Publishing(screen) = &p else {
        panic!()
    };
    assert!(screen.viewers.is_empty());
    assert!(p.retire("next"));
    assert!(matches!(p, Publication::Idle));
}

#[test]
fn only_trusted_joins_and_same_room_subscriptions_to_the_screen_count() {
    let all = Audiences::default();
    let (mut owner, mut changes) = all.open(true);
    let (mut other, untouched) = all.open(false);
    let (mut guest, _) = all.open(false);
    let screen = publish("video", lk::TrackSource::ScreenShare);
    owner.observe_server(&screen);
    owner.observe_server(&join("", "a"));
    owner.observe_server(&join("one", ""));
    owner.observe_server(&join("one", "a"));
    owner.observe_server(&publish("cam", lk::TrackSource::Camera));
    assert!(!changes.has_changed().unwrap());
    owner.observe_server(&screen);
    let _ = changes.borrow_and_update();
    other.observe_server(&join("two", "b"));
    other.observe_server(&join("one", "b"));
    other.observe_server(&screen);
    assert!(!untouched.has_changed().unwrap());
    let request = watch("video", true, true);
    owner.observe_viewer(&request);
    other.observe_viewer(&request);
    guest.observe_viewer(&request);
    guest.observe_server(&join("one", "c"));
    guest.observe_viewer(&watch("sound", true, false));
    assert!(!changes.has_changed().unwrap());
    guest.observe_viewer(&request);
    assert!(
        matches!(&*changes.borrow_and_update(), Publication::Publishing(s) if s.viewers == ["c"])
    );
    guest.observe_server(&signal(In::SubscriptionResponse(
        lk::SubscriptionResponse {
            track_sid: "video".into(),
            err: 1,
        },
    )));
    assert!(
        matches!(&*changes.borrow_and_update(), Publication::Publishing(s) if s.viewers.is_empty())
    );
    owner.observe_server(&signal(In::TrackUnpublished(
        lk::TrackUnpublishedResponse {
            track_sid: "video".into(),
        },
    )));
    guest.observe_viewer(&request);
    assert!(matches!(*changes.borrow(), Publication::Idle));
    drop(owner);
    assert!(all.0.lock().unwrap().is_empty());
}

type Socket = WebSocketStream<TcpStream>;

async fn next(socket: &mut Socket) -> Message {
    loop {
        let message = socket.next().await.unwrap().unwrap();
        if !message.is_ping() && !message.is_pong() {
            return message;
        }
    }
}

async fn forward(from: &mut Socket, to: &mut Socket, bytes: Vec<u8>) {
    from.send(Message::binary(bytes.clone())).await.unwrap();
    assert_eq!(next(to).await, Message::binary(bytes));
}

async fn check(socket: &mut Socket, viewers: &[&str]) {
    let Message::Text(text) = next(socket).await else {
        panic!()
    };
    let screen: ScreenAudience = serde_json::from_str(&text).unwrap();
    assert_eq!(screen.video, "video");
    assert_eq!(screen.viewers, viewers);
}

#[tokio::test]
async fn proxy_delivers_watch_stop_and_disconnect_only_to_publisher() {
    let private = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let public = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = public.local_addr().unwrap();
    let upstream = format!("ws://{}/rtc", private.local_addr().unwrap());
    let all = Audiences::default();
    let router = axum::Router::new().route(
        "/rtc",
        axum::routing::get(
            move |ws: WebSocketUpgrade, Query(query): Query<HashMap<String, String>>| async move {
                let audience = all.open(query.contains_key("audience"));
                ws.on_upgrade(move |socket| async move {
                    super::super::relay(
                        socket,
                        upstream.parse().unwrap(),
                        4096,
                        &AppConfig::from_env().unwrap(),
                        audience,
                    )
                    .await;
                })
            },
        ),
    );
    let task = tokio::spawn(async move { axum::serve(public, router).await.unwrap() });
    timeout(Duration::from_secs(6), async {
        let private = &private;
        let connect = |option: &'static str| async move {
            let (client, _) = client_async(
                format!("ws://{address}/rtc{option}"),
                TcpStream::connect(address).await.unwrap(),
            )
            .await
            .unwrap();
            let server = accept_async(private.accept().await.unwrap().0)
                .await
                .unwrap();
            (client, server)
        };
        let (mut host, mut publisher) = connect("?audience=1").await;
        let (mut viewer, mut subscriber) = connect("").await;
        forward(&mut publisher, &mut host, join("one", "a")).await;
        forward(&mut subscriber, &mut viewer, join("one", "b")).await;
        forward(
            &mut publisher,
            &mut host,
            publish("video", lk::TrackSource::ScreenShare),
        )
        .await;
        check(&mut host, &[]).await;
        for subscribe in [true, false, true] {
            forward(
                &mut viewer,
                &mut subscriber,
                watch("video", subscribe, false),
            )
            .await;
            check(&mut host, if subscribe { &["b"] } else { &[] }).await;
            // The old viewer still gets precisely the upstream binary frames.
            forward(&mut subscriber, &mut viewer, vec![1, 2, 3]).await;
        }
        viewer.close(None).await.unwrap();
        check(&mut host, &[]).await;
    })
    .await
    .unwrap();
    task.abort();
}
