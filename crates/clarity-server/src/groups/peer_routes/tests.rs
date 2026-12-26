use super::*;

struct Call {
    routes: Routes,
    now: Instant,
    sequence: u32,
}

impl Call {
    fn new(names: &[&str]) -> Self {
        let mut routes = Routes::default();
        for name in names {
            routes.join(name, Some(MediaPreference::Automatic));
        }
        let mut call = Self {
            routes,
            now: Instant::now(),
            sequence: 0,
        };
        call.publish(CallScreen::Live {
            id: "one".into(),
            sound: true,
        });
        call
    }
    fn commit(&mut self) {
        self.routes.rebuild(self.now, || {
            self.sequence += 1;
            self.sequence.to_string()
        });
    }
    fn apply(&mut self, who: &str, req: PeerRequest) {
        if matches!(self.routes.handle(who, req, self.now), Effect::Layout) {
            self.commit();
        }
    }
    fn publish(&mut self, screen: CallScreen) {
        self.apply(
            "a",
            PeerRequest::Publish {
                media: PeerMedia {
                    microphone: true,
                    screen,
                },
            },
        );
    }
    fn watch(&mut self, who: &str) {
        self.apply(
            who,
            PeerRequest::Watch {
                id: "a/one".into(),
                saving: false,
            },
        );
    }
    fn flows(&self, who: &str) -> Vec<PeerLink> {
        let PeerEvent::Layout { links, .. } = self.routes.layout(who).unwrap() else {
            panic!()
        };
        links
    }
    fn picture(&self, who: &str) -> MediaRoute {
        self.flows(who)
            .into_iter()
            .find(|f| matches!(f.source, PeerSource::Screen { .. }))
            .unwrap()
            .route
    }
    fn id(&self, who: &str) -> String {
        let MediaRoute::Peer { id } = self.picture(who) else {
            panic!()
        };
        id
    }
    fn poor(&mut self, links: &[&str]) {
        self.now += Duration::from_secs(2);
        for link in links {
            self.apply(
                "a",
                PeerRequest::Feedback {
                    link: (*link).into(),
                    limited: true,
                },
            );
        }
    }
}

#[test]
fn gauges_distinguish_peer_copies_from_shared_uploads_and_why_they_are_used() {
    let count = |call: &Call| {
        let mut totals = RouteCounts::default();
        call.routes.count_into(&mut totals);
        totals
    };
    let mut c = Call::new(&["a", "b", "c", "d"]);
    assert_eq!(
        count(&c),
        RouteCounts {
            peer_microphones: 3,
            ..Default::default()
        }
    );
    for who in ["b", "c", "d"] {
        c.watch(who);
    }
    let (b, other) = (c.id("b"), c.id("c"));
    for _ in 0..3 {
        c.poor(&[&b, &other]);
    }
    assert_eq!(
        count(&c),
        RouteCounts {
            peer_microphones: 3,
            peer_screens: 1,
            sfu_screens: 1,
            capacity: 2,
            ..Default::default()
        }
    );
    c.routes.join("older", None);
    c.apply(
        "d",
        PeerRequest::Prefer {
            preference: MediaPreference::Server,
        },
    );
    assert_eq!(
        count(&c),
        RouteCounts {
            peer_microphones: 2,
            requested: 2,
            capacity: 2,
            sfu_screens: 1,
            sfu_microphones: 1,
            legacy_seats: 1,
            ..Default::default()
        }
    );
    c.publish(CallScreen::Off);
    let mut totals = count(&c);
    assert_eq!(
        totals,
        RouteCounts {
            peer_microphones: 2,
            requested: 1,
            sfu_microphones: 1,
            legacy_seats: 1,
            ..Default::default()
        }
    );
    Call::new(&["a", "b"]).routes.count_into(&mut totals);
    assert_eq!((totals.peer_microphones, totals.sfu_microphones), (3, 1));
}

#[test]
fn a_viewer_can_watch_four_screens_and_must_release_one_before_a_fifth() {
    let mut c = Call::new(&["a", "b", "c", "d", "e", "viewer"]);
    for who in ["b", "c", "d", "e"] {
        c.apply(
            who,
            PeerRequest::Publish {
                media: PeerMedia {
                    microphone: false,
                    screen: CallScreen::Live {
                        id: "one".into(),
                        sound: false,
                    },
                },
            },
        );
    }
    let watch = |c: &mut Call, who: &str| {
        c.apply(
            "viewer",
            PeerRequest::Watch {
                id: format!("{who}/one"),
                saving: false,
            },
        );
    };
    let count = |c: &Call| {
        c.flows("viewer")
            .iter()
            .filter(|f| matches!(f.source, PeerSource::Screen { .. }))
            .count()
    };
    for (index, who) in ["a", "b", "c", "d"].into_iter().enumerate() {
        watch(&mut c, who);
        assert_eq!(count(&c), index + 1);
    }
    watch(&mut c, "e");
    assert_eq!(count(&c), 4);
    c.apply("viewer", PeerRequest::Stop { id: "b/one".into() });
    assert_eq!(count(&c), 3);
    watch(&mut c, "e");
    assert_eq!(count(&c), 4);
}

#[test]
fn two_people_send_microphones_direct_and_no_unwatched_screen() {
    let mut c = Call::new(&["a", "b"]);
    assert_eq!(c.flows("a").len(), 1);
    c.apply(
        "b",
        PeerRequest::Publish {
            media: PeerMedia {
                microphone: true,
                ..Default::default()
            },
        },
    );
    c.watch("b");
    let id = c.id("b");
    for _ in 0..6 {
        c.poor(&[&id]);
    }
    assert_eq!(c.flows("a").len(), 3);
    assert!(
        c.flows("a")
            .iter()
            .all(|f| matches!(f.route, MediaRoute::Peer { .. }))
    );
    c.apply("b", PeerRequest::Stop { id: "a/one".into() });
    assert_eq!(c.flows("a").len(), 2);
    c.apply(
        "a",
        PeerRequest::Publish {
            media: PeerMedia::default(),
        },
    );
    assert_eq!(c.flows("b").len(), 1);
}

#[test]
fn joining_an_older_client_never_starts_an_unwatched_screen_upload() {
    let mut c = Call::new(&["a", "b"]);
    c.routes.join("older", None);
    c.commit();
    c.apply(
        "a",
        PeerRequest::Prefer {
            preference: MediaPreference::Server,
        },
    );
    assert!(
        c.flows("a")
            .iter()
            .all(|f| f.source == PeerSource::Microphone)
    );
    c.apply(
        "a",
        PeerRequest::Prefer {
            preference: MediaPreference::Automatic,
        },
    );
    c.watch("b");
    assert_eq!(
        c.flows("a")
            .iter()
            .filter(|f| f.source != PeerSource::Microphone)
            .count(),
        1
    );
    assert!(matches!(c.picture("b"), MediaRoute::Peer { .. }));
    c.routes.leave("b");
    c.commit();
    assert!(
        c.flows("a")
            .iter()
            .all(|f| f.source == PeerSource::Microphone)
    );
}

#[test]
fn older_viewers_follow_the_current_video_subscription_only() {
    use livekit_protocol::{self as lk, signal_request, signal_response};
    use prost::Message;

    let mut c = Call::new(&["a", "b"]);
    c.routes.join("older", None);
    c.commit();
    let mut video = lk::TrackInfo {
        sid: "TR_browser".into(),
        name: "clarity-peer-one".into(),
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
    let watching = |c: &Call| {
        c.flows("a").iter().any(|f| {
            f.route == MediaRoute::Legacy
                && matches!(f.source, PeerSource::Screen { sound: true, .. })
        })
    };
    assert!(!c.routes.legacy("older", &select("TR_browser", true)));
    assert!(!c.routes.legacy("older", &roster(&video, true)));
    assert!(!c.routes.legacy("b", &select("TR_browser", true)));
    assert!(!c.routes.legacy("older", &select("TR_sound", true)));
    assert!(c.routes.legacy("older", &select("TR_browser", true)));
    assert!(!c.routes.legacy("older", &select("TR_browser", true)));
    c.commit();
    assert!(!watching(&c));
    c.apply(
        "a",
        PeerRequest::Prefer {
            preference: MediaPreference::Server,
        },
    );
    assert!(watching(&c));
    video.muted = true;
    assert!(!c.routes.legacy("older", &roster(&video, false)));
    c.publish(CallScreen::Paused {
        id: "one".into(),
        sound: true,
    });
    assert!(!watching(&c));
    c.publish(CallScreen::Live {
        id: "one".into(),
        sound: true,
    });
    assert!(watching(&c));
    assert!(c.routes.legacy("older", &select("TR_browser", false)));
    c.commit();
    assert!(!watching(&c));
    assert!(c.routes.legacy("older", &select("TR_browser", true)));
    c.publish(CallScreen::Live {
        id: "TR_native".into(),
        sound: true,
    });
    assert!(!watching(&c));
    video.sid = "TR_native".into();
    video.name = "screen".into();
    video.muted = false;
    // The new announcement already retired the previous subscriber's SID.
    assert!(!c.routes.legacy("older", &roster(&video, false)));
    assert!(!c.routes.legacy("older", &select("TR_browser", true)));
    assert!(c.routes.legacy("older", &select("TR_native", true)));
    c.commit();
    assert!(watching(&c));
    c.routes.leave("older");
    c.commit();
    assert!(!watching(&c));
    assert!(!c.routes.legacy("older", &select("TR_native", true)));
}

#[test]
fn server_preference_needs_a_watch_and_loses_the_last_one_on_stop_or_disconnect() {
    let mut c = Call::new(&["a", "b", "c"]);
    c.apply(
        "a",
        PeerRequest::Prefer {
            preference: MediaPreference::Server,
        },
    );
    let screens = |c: &Call| {
        c.flows("a")
            .into_iter()
            .filter(|f| matches!(f.source, PeerSource::Screen { sound: true, .. }))
            .map(|f| (f.subscriber, f.route))
            .collect::<Vec<_>>()
    };
    assert!(screens(&c).is_empty());
    c.watch("a");
    assert!(screens(&c).is_empty());
    c.watch("b");
    c.watch("c");
    assert_eq!(screens(&c).len(), 2);
    c.apply("b", PeerRequest::Stop { id: "a/one".into() });
    assert_eq!(screens(&c), [("c".into(), MediaRoute::Requested)]);
    c.apply("c", PeerRequest::Stop { id: "a/one".into() });
    assert!(screens(&c).is_empty());
    c.watch("b");
    assert_eq!(screens(&c), [("b".into(), MediaRoute::Requested)]);
    c.routes.leave("b");
    c.commit();
    assert!(screens(&c).is_empty());
    assert_eq!(c.flows("a").len(), 1);
}

#[test]
fn only_congested_viewers_move_and_last_viewer_returns_to_peer() {
    let mut c = Call::new(&["a", "b", "c", "d"]);
    for p in ["b", "c", "d"] {
        c.watch(p);
    }
    let (b, peer_c, d) = (c.id("b"), c.id("c"), c.id("d"));
    for _ in 0..3 {
        c.poor(&[&b]);
    }
    assert_eq!(c.id("b"), b);
    c.poor(&[&b, &peer_c]);
    c.poor(&[&b, &peer_c]);
    assert_eq!(c.id("c"), peer_c);
    c.poor(&[&b, &peer_c]);
    assert_eq!(c.picture("b"), MediaRoute::Capacity);
    assert_eq!(c.picture("c"), MediaRoute::Capacity);
    assert_eq!(c.id("d"), d);
    assert!(
        c.flows("a")
            .iter()
            .filter(|f| f.source == PeerSource::Microphone)
            .all(|f| matches!(f.route, MediaRoute::Peer { .. }))
    );
    c.routes.leave("c");
    c.commit();
    assert_ne!(c.id("b"), b);
    c.poor(&[&b, &peer_c]);
    assert_eq!(c.id("d"), d);
}

#[test]
fn only_the_sender_can_move_microphones_and_a_new_unmute_starts_direct() {
    let mut c = Call::new(&["a", "b", "c", "d"]);
    c.watch("b");
    let screen = c.id("b");
    let audio = |call: &Call, who: &str| {
        call.flows(who)
            .into_iter()
            .find(|link| link.source == PeerSource::Microphone && link.publisher == "a")
            .unwrap()
            .route
    };
    let peer = |call: &Call, who: &str| {
        let MediaRoute::Peer { id } = audio(call, who) else {
            panic!("expected peer audio")
        };
        id
    };
    let (b, other, healthy) = (peer(&c, "b"), peer(&c, "c"), peer(&c, "d"));
    for _ in 0..3 {
        c.apply(
            "b",
            PeerRequest::Feedback {
                link: b.clone(),
                limited: true,
            },
        );
        c.poor(&[&other, &screen]);
    }
    // A listener's report and pressure on a different publication cannot
    // supply the second constrained microphone path.
    assert_eq!(peer(&c, "c"), other);
    assert_eq!(c.id("b"), screen);
    c.now += Duration::from_secs(13);
    for _ in 0..3 {
        c.poor(&[&b]);
    }
    assert_eq!(peer(&c, "b"), b);
    for _ in 0..3 {
        c.poor(&[&other, &b]);
    }
    assert_eq!(audio(&c, "b"), MediaRoute::Capacity);
    assert_eq!(audio(&c, "c"), MediaRoute::Capacity);
    assert_eq!(peer(&c, "d"), healthy);
    let live = CallScreen::Live {
        id: "one".into(),
        sound: true,
    };
    c.apply(
        "a",
        PeerRequest::Publish {
            media: PeerMedia {
                microphone: false,
                screen: live.clone(),
            },
        },
    );
    assert_eq!(c.flows("a").len(), 1);
    assert_eq!(c.id("b"), screen);
    c.publish(live);
    assert_ne!(peer(&c, "b"), b);
    assert_ne!(peer(&c, "c"), other);
    assert_ne!(peer(&c, "d"), healthy);
    assert_eq!(c.id("b"), screen);
}

#[test]
fn deliberate_server_choice_applies_both_ways_without_moving_other_peers() {
    let mut c = Call::new(&["a", "b", "c"]);
    c.watch("b");
    c.watch("c");
    c.apply(
        "b",
        PeerRequest::Publish {
            media: PeerMedia {
                microphone: true,
                ..Default::default()
            },
        },
    );
    let old = c.id("b");
    let retained = c.id("c");
    c.apply(
        "b",
        PeerRequest::Prefer {
            preference: MediaPreference::Server,
        },
    );
    assert_eq!(c.flows("b").len(), 4);
    assert!(
        c.flows("b")
            .iter()
            .all(|f| f.route == MediaRoute::Requested)
    );
    assert_eq!(c.id("c"), retained);
    c.apply(
        "b",
        PeerRequest::Prefer {
            preference: MediaPreference::Automatic,
        },
    );
    assert_ne!(c.id("b"), old);
    c.routes.join("d", None);
    c.commit();
    assert!(c.routes.layout("d").is_none());
    assert!(!c.flows("a").iter().any(|f| f.subscriber == "d"));
    assert_eq!(c.id("c"), retained);
}

#[test]
fn an_older_participant_requires_explicit_consent_to_forward_audio() {
    let mut c = Call::new(&["a"]);
    c.routes.join("old", None);
    c.commit();
    let Some(PeerEvent::Layout { legacy, links, .. }) = c.routes.layout("a") else {
        panic!()
    };
    assert_eq!(legacy, ["old"]);
    assert!(links.is_empty());
    c.apply(
        "a",
        PeerRequest::Prefer {
            preference: MediaPreference::Server,
        },
    );
    assert_eq!(c.flows("a").len(), 1);
    assert_eq!(c.flows("a")[0].route, MediaRoute::Legacy);
    c.apply(
        "a",
        PeerRequest::Prefer {
            preference: MediaPreference::Automatic,
        },
    );
    assert!(c.flows("a").is_empty());
}

#[test]
fn signaling_cannot_add_sound_or_another_source_to_a_silent_screen() {
    let mut c = Call::new(&["a", "b"]);
    c.publish(CallScreen::Live {
        id: "one".into(),
        sound: false,
    });
    c.watch("b");
    let link = c.id("b");
    let signal = |signal| PeerRequest::Signal {
        link: link.clone(),
        signal,
    };
    let video = "v=0\r\nm=video 9 UDP/TLS/RTP/SAVPF 96\r\n";
    let audio = "m=audio 9 UDP/TLS/RTP/SAVPF 111\r\n";
    assert!(valid_sdp(
        &PeerSource::Microphone,
        &format!("v=0\r\n{audio}")
    ));
    assert!(!valid_sdp(&PeerSource::Microphone, video));
    for invalid in [
        PeerSignal::Offer {
            sdp: format!("{video}{audio}"),
        },
        PeerSignal::Offer {
            sdp: format!("{video}m=application 9 UDP/DTLS/SCTP webrtc-datachannel\r\n"),
        },
        PeerSignal::Candidate {
            line: 1,
            value: "candidate:x".into(),
        },
    ] {
        assert!(matches!(
            c.routes.handle("a", signal(invalid), c.now),
            Effect::None
        ));
    }
    let valid = signal(PeerSignal::Offer { sdp: video.into() });
    assert!(matches!(
        c.routes.handle("a", valid, c.now),
        Effect::To(_, _)
    ));
}

#[test]
fn only_current_endpoints_signal_their_own_direction() {
    let mut c = Call::new(&["a", "b", "c"]);
    c.watch("b");
    let link = c.id("b");
    let sdp = "v=0\r\nm=video 9 UDP/TLS/RTP/SAVPF 96\r\nm=audio 9 UDP/TLS/RTP/SAVPF 111\r\n";
    let offer = PeerRequest::Signal {
        link: link.clone(),
        signal: PeerSignal::Offer { sdp: sdp.into() },
    };
    let answer = PeerRequest::Signal {
        link: link.clone(),
        signal: PeerSignal::Answer { sdp: sdp.into() },
    };
    let ice = PeerRequest::Signal {
        link: link.clone(),
        signal: PeerSignal::Candidate {
            line: 0,
            value: "candidate:x".into(),
        },
    };
    for (from, to, message) in [
        ("a", "b", offer.clone()),
        ("b", "a", answer.clone()),
        ("b", "a", ice.clone()),
    ] {
        assert!(matches!(c.routes.handle(from, message, c.now), Effect::To(id, _) if id == to));
    }
    for (who, request) in [
        ("c", offer.clone()),
        ("c", ice),
        ("b", offer.clone()),
        ("a", answer),
    ] {
        assert!(matches!(c.routes.handle(who, request, c.now), Effect::None));
    }
    c.now += Duration::from_secs(3);
    c.apply("c", PeerRequest::Retry { link: link.clone() });
    assert_eq!(c.id("b"), link);
    c.apply("b", PeerRequest::Retry { link: link.clone() });
    assert_ne!(c.id("b"), link);
    assert!(matches!(c.routes.handle("a", offer, c.now), Effect::None));
}

#[test]
fn pause_preserves_a_watch_but_new_share_and_departure_require_a_new_selection() {
    let mut c = Call::new(&["a", "b"]);
    c.watch("b");
    let first = c.id("b");
    c.apply(
        "b",
        PeerRequest::Watch {
            id: "a/one".into(),
            saving: true,
        },
    );
    assert_eq!(first, c.id("b"));
    c.publish(CallScreen::Paused {
        id: "one".into(),
        sound: true,
    });
    assert_eq!(c.flows("b").len(), 1);
    c.publish(CallScreen::Live {
        id: "one".into(),
        sound: false,
    });
    assert_ne!(first, c.id("b"));
    assert!(
        c.flows("a")
            .iter()
            .any(|f| f.saving && matches!(f.source, PeerSource::Screen { sound: false, .. }))
    );
    c.publish(CallScreen::Live {
        id: "two".into(),
        sound: true,
    });
    c.watch("b");
    assert_eq!(c.flows("b").len(), 1);
    c.routes.leave("a");
    c.commit();
    assert!(c.flows("b").is_empty());
}

#[test]
fn consecutive_audio_reports_can_be_further_apart_than_the_stats_poll() {
    let t = Instant::now();
    let once = Pressure::Clear.sample(t, true);
    let twice = once.sample(t + Duration::from_secs(8), true);
    let last = t + Duration::from_secs(18);
    assert_eq!(twice.sample(last, true), Pressure::Limited(last));
}

#[test]
fn pressure_needs_fresh_separate_samples_and_recovers_on_good_feedback() {
    let t = Instant::now();
    let second = t + Duration::from_secs(2);
    let once = Pressure::Clear.sample(t, true);
    assert_eq!(once.sample(t, true), once);
    let twice = once.sample(second, true);
    assert_eq!(twice.sample(second, false), Pressure::Clear);
    let later = second + Duration::from_secs(13);
    assert_eq!(twice.sample(later, true), Pressure::Once(later));
    let limited = twice.sample(t + Duration::from_secs(4), true);
    assert!(matches!(limited, Pressure::Limited(_)));
    assert_eq!(limited.sample(later, false), Pressure::Clear);
}
