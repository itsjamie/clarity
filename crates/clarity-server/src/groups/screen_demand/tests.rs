use super::*;

const ONE: &str = "08ad10d3-57cc-48ff-968f-fa97450a6c61";
const TWO: &str = "8b6a09e4-4085-4c99-9762-5bdf066bcccb";

fn room() -> Demand {
    let mut room = Demand::default();
    for id in ["a", "b", "c"] {
        room.join(id, true);
    }
    room
}

fn publish(id: &str, paused: bool) -> ScreenRequest {
    let id = id.to_owned();
    ScreenRequest::Publish {
        screen: if paused {
            CallScreen::Paused { id, sound: true }
        } else {
            CallScreen::Live { id, sound: true }
        },
    }
}

fn choose(ids: &[&str]) -> ScreenRequest {
    ScreenRequest::Select {
        ids: ids.iter().map(|id| id.to_string()).collect(),
    }
}

fn upload(room: &Demand) -> ScreenUpload {
    let ScreenEvent::Update { upload, .. } = room.update("a").unwrap() else {
        panic!()
    };
    upload
}

#[test]
fn an_offer_is_discoverable_without_sending_and_only_the_last_stop_revokes_it() {
    let mut room = room();
    assert!(room.apply("a", publish(ONE, false)));
    assert!(!room.apply("a", publish(ONE, false)));
    assert_eq!(upload(&room), ScreenUpload::Off);
    let Some(ScreenEvent::Update { screens, .. }) = room.update("b") else {
        panic!()
    };
    assert_eq!(screens.len(), 1);
    assert_eq!(screens[0].publisher, "a");
    let key = format!("a/{ONE}");
    let sending = ScreenUpload::Sending { id: ONE.into() };
    assert!(!room.apply("a", choose(&[&key])));
    assert!(!room.apply("other", choose(&[&key])));
    assert!(room.apply("b", choose(&[&key])));
    assert!(!room.apply("b", choose(&[&key])));
    assert_eq!(upload(&room), sending);
    assert!(room.apply("c", choose(&[&key])));
    assert!(room.apply("b", choose(&[])));
    assert_eq!(upload(&room), sending);
    assert!(room.apply("a", publish(ONE, true)));
    assert_eq!(
        upload(&room),
        ScreenUpload::Announced {
            id: ONE.into(),
            paused: true
        }
    );
    assert!(room.apply("a", publish(ONE, false)));
    assert_eq!(upload(&room), sending);
    room.leave("c");
    assert_eq!(upload(&room), ScreenUpload::Off);
    assert!(!room.apply("c", choose(&[&key])));
}

#[test]
fn four_watches_survive_a_fifth_request_until_one_is_released() {
    let mut room = Demand::default();
    room.join("viewer", true);
    let publishers = ["a", "b", "c", "d", "e"];
    for publisher in publishers {
        room.join(publisher, true);
        assert!(room.apply(publisher, publish(ONE, false)));
    }
    let keys = publishers.map(|id| format!("{id}/{ONE}"));
    let select = |range: std::ops::Range<usize>| ScreenRequest::Select {
        ids: keys[range].to_vec(),
    };
    let sending = |room: &Demand| {
        publishers.map(|id| {
            matches!(
                room.update(id),
                Some(ScreenEvent::Update {
                    upload: ScreenUpload::Sending { .. },
                    ..
                })
            )
        })
    };
    assert!(room.apply("viewer", select(0..4)));
    assert_eq!(sending(&room), [true, true, true, true, false]);
    assert!(!room.apply("viewer", select(0..5)));
    assert_eq!(sending(&room), [true, true, true, true, false]);
    assert!(room.apply("viewer", select(1..5)));
    assert_eq!(sending(&room), [false, true, true, true, true]);
    room.leave("viewer");
    assert_eq!(sending(&room), [false; 5]);
}

#[test]
fn stale_self_and_excess_selections_cannot_authorize_a_replacement() {
    let mut room = room();
    let key = format!("a/{ONE}");
    assert!(!room.apply("a", publish("bogus", false)));
    assert!(!room.apply("absent", publish(ONE, false)));
    assert!(!room.apply("b", choose(&[&key])));
    assert!(room.apply("a", publish(ONE, false)));
    assert!(!room.apply("b", choose(&[key.as_str(); 5])));
    assert_eq!(upload(&room), ScreenUpload::Off);
    assert!(room.apply("c", publish(ONE, false)));
    assert!(room.apply("b", choose(&[&key, &format!("c/{ONE}")])));
    assert!(!room.apply(
        "b",
        choose(&[&format!("c/{ONE}"), &key, &format!("c/{ONE}")])
    ));
    assert!(room.apply("a", publish(TWO, false)));
    assert_eq!(upload(&room), ScreenUpload::Off);
    assert!(room.apply("a", publish(ONE, false)));
    assert_eq!(upload(&room), ScreenUpload::Off);
    assert!(room.apply("b", choose(&[&key])));
    assert!(room.apply(
        "a",
        ScreenRequest::Publish {
            screen: CallScreen::Off
        }
    ));
    assert!(room.apply("a", publish(ONE, false)));
    assert_eq!(upload(&room), ScreenUpload::Off);
    room.leave("a");
    assert!(room.update("a").is_none());
    assert!(!room.apply("b", choose(&[&key])));
}

#[test]
fn older_viewers_follow_the_current_video_subscription_only() {
    use livekit_protocol::{self as lk, signal_request, signal_response};
    use prost::Message;

    let mut room = room();
    room.join("older", false);
    assert!(room.apply("a", publish(ONE, false)));
    let mut video = lk::TrackInfo {
        sid: "TR_browser".into(),
        name: format!("clarity-screen-{ONE}"),
        r#type: lk::TrackType::Video.into(),
        source: lk::TrackSource::ScreenShare.into(),
        ..Default::default()
    };
    let roster = |track: &lk::TrackInfo, join: bool| {
        let people = vec![lk::ParticipantInfo {
            identity: "a".into(),
            tracks: vec![
                lk::TrackInfo {
                    sid: "TR_sound".into(),
                    source: lk::TrackSource::ScreenShareAudio.into(),
                    ..Default::default()
                },
                track.clone(),
            ],
            ..Default::default()
        }];
        let message = if join {
            signal_response::Message::Join(lk::JoinResponse {
                other_participants: people,
                ..Default::default()
            })
        } else {
            signal_response::Message::Update(lk::ParticipantUpdate {
                participants: people,
            })
        };
        LegacyEvent::from_server(
            &lk::SignalResponse {
                message: Some(message),
            }
            .encode_to_vec(),
        )
        .unwrap()
    };
    let select = |sid: &str, subscribe: bool| {
        let subscription = lk::UpdateSubscription {
            track_sids: if subscribe { vec![sid.into()] } else { vec![] },
            participant_tracks: vec![lk::ParticipantTracks {
                participant_sid: "PA_a".into(),
                track_sids: vec![sid.into()],
            }],
            subscribe,
        };
        let message = signal_request::Message::Subscription(subscription);
        LegacyEvent::from_viewer(
            &lk::SignalRequest {
                message: Some(message),
            }
            .encode_to_vec(),
        )
        .unwrap()
    };
    let idle = ScreenUpload::Announced {
        id: ONE.into(),
        paused: false,
    };
    assert_eq!(upload(&room), idle);
    assert!(room.update("older").is_none());
    assert!(!room.apply("older", publish(TWO, false)));
    assert!(!room.legacy("older", &select("TR_browser", true)));
    assert!(!room.legacy("older", &roster(&video, true)));
    assert!(!room.legacy("b", &select("TR_browser", true)));
    assert!(!room.legacy("older", &select("TR_sound", true)));
    assert_eq!(upload(&room), idle);
    assert!(room.legacy("older", &select("TR_browser", true)));
    assert!(!room.legacy("older", &select("TR_browser", true)));
    video.muted = true;
    assert!(!room.legacy("older", &roster(&video, false)));
    assert_eq!(upload(&room), ScreenUpload::Sending { id: ONE.into() });
    assert!(room.legacy("older", &select("TR_browser", false)));
    assert_eq!(upload(&room), idle);
    assert!(room.legacy("older", &select("TR_browser", true)));
    video.sid = "TR_replacement".into();
    assert!(room.legacy("older", &roster(&video, false)));
    assert!(!room.legacy("older", &select("TR_browser", true)));
    assert_eq!(upload(&room), idle);
    assert!(room.legacy("older", &select("TR_replacement", true)));
    room.leave("older");
    assert_eq!(upload(&room), ScreenUpload::Off);
    assert!(!room.legacy("older", &select("TR_replacement", true)));
}
