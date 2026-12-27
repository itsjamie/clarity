use super::*;

fn peer() -> lk::ParticipantInfo {
    lk::ParticipantInfo {
        identity: "p".into(),
        sid: "PA_speaker".into(),
        name: "clr-ABCD-EFGH".into(),
        tracks: vec![
            virtual_track("TR_mic", lk::TrackSource::Microphone, false),
            virtual_track("TR_video", lk::TrackSource::ScreenShare, false),
            virtual_track("TR_sound", lk::TrackSource::ScreenShareAudio, false),
        ],
        ..Default::default()
    }
}

fn plan() -> Plan {
    let media = PeerMedia {
        microphone: true,
        screen: CallScreen::Live {
            id: "p/v".into(),
            sound: true,
        },
    };
    let members = vec![
        PeerMember {
            identity: "p".into(),
            media,
        },
        PeerMember {
            identity: "me".into(),
            media: PeerMedia::default(),
        },
    ];
    let link = |id: &str, source| PeerLink {
        publisher: "p".into(),
        subscriber: "me".into(),
        source,
        saving: false,
        route: MediaRoute::Peer { id: id.into() },
    };
    Plan::new(
        "me",
        MediaPreference::Automatic,
        members,
        vec![],
        vec![
            link("m", PeerSource::Microphone),
            link(
                "v",
                PeerSource::Screen {
                    id: "p/v".into(),
                    sound: true,
                },
            ),
        ],
    )
    .unwrap()
}

#[test]
fn a_handoff_keeps_the_selected_slot_level_and_quality_and_changes_only_real_subscriptions() {
    let info = peer();
    let mut plan = plan();
    let mut roster = Roster {
        catalog: Default::default(),
        local: "PA_me".into(),
        peers: BTreeMap::new(),
    };
    let people = BTreeMap::from([(info.identity.clone(), info.clone())]);
    roster.update(vec![plan.project(&info)]);
    let user = || "PA_speaker";
    let speaker = roster.peer(user()).unwrap().clone();
    assert_eq!(speaker.microphone, RemoteMic::Open);
    assert_eq!(roster.watch(&speaker, true), Some("p/v".into()));
    let before = roster.peer(user()).unwrap().clone();
    assert!(roster.screen_volume(&before, 36));
    assert!(roster.quality(&before, true).is_some());
    assert_eq!(
        plan.watching(&roster),
        BTreeMap::from([("p/v".into(), true)])
    );
    assert!(plan.forwarded(&people, &roster).subscriptions.is_empty());
    assert_eq!(plan.routing(&people, &BTreeSet::new()), VoiceRouting::Peer);
    plan.links[1].route = MediaRoute::Capacity;
    assert_eq!(
        plan.routing(&people, &BTreeSet::new()),
        VoiceRouting::Mixed { capacity: true }
    );
    roster.update(vec![plan.project(&info)]);
    let routes = plan.forwarded(&people, &roster);
    assert_eq!(
        routes.subscriptions,
        BTreeSet::from(["TR_video".into(), "TR_sound".into()])
    );
    assert_eq!(
        routes.sounds,
        [("PA_speaker".into(), "TR_sound".into(), 36)]
    );
    assert_eq!(routes.videos["TR_video"], ("p/v".into(), true));
    let RemoteScreen::Watching { frames, .. } = &before.screen else {
        panic!()
    };
    assert!(Arc::ptr_eq(frames, &routes.screens[0].2));
    plan.links[0].route = MediaRoute::Requested;
    assert_eq!(
        plan.routing(&people, &BTreeSet::new()),
        VoiceRouting::Server { capacity: true }
    );
    assert_eq!(
        plan.forwarded(&people, &roster).microphones,
        [("PA_speaker".into(), "TR_mic".into())]
    );
    roster.watch(&before, false).unwrap();
    assert!(plan.watching(&roster).is_empty());
    assert_eq!(
        plan.forwarded(&people, &roster).subscriptions,
        BTreeSet::from(["TR_mic".into()])
    );
}

#[test]
fn peer_screen_stats_follow_the_logical_watch_across_a_server_handoff() {
    let mut plan = plan();
    let mut roster = Roster {
        catalog: Catalog::Tracks,
        local: "PA_me".into(),
        peers: BTreeMap::new(),
    };
    let info = peer();
    roster.update(vec![plan.project(&info)]);
    let speaker = roster.peer(&info.sid).unwrap().clone();
    let id = roster.watch(&speaker, true).unwrap();
    for (route, kbps) in [
        (MediaRoute::Peer { id: "v".into() }, 120),
        (MediaRoute::Requested, 240),
    ] {
        plan.links[1].route = route;
        roster.update(vec![plan.project(&info)]);
        let reading = ScreenStats {
            kbps,
            decoded_frames: 1,
            ..Default::default()
        };
        let (changed, _) = roster.sample_screens(false, &[(id.clone(), reading)], Instant::now());
        assert!(changed);
        let RemoteScreen::Watching { stats, .. } = &roster.peer(&info.sid).unwrap().screen else {
            panic!()
        };
        assert_eq!(*stats, Some(reading));
    }
}

#[test]
fn stale_grants_cannot_reopen_capture_or_a_stopped_watch() {
    let mut plan = plan();
    let inactive = PeerMedia::default();
    let live = |screen| PeerMedia {
        microphone: false,
        screen,
    };
    let watching = BTreeMap::from([("p/v".to_owned(), false)]);
    let none = BTreeMap::new();
    assert_eq!(plan.wanted("me", &inactive, &watching).len(), 2);
    assert_eq!(plan.wanted("me", &inactive, &none).len(), 1);
    assert!(plan.wanted("p", &inactive, &none).is_empty());
    assert_eq!(
        plan.wanted(
            "p",
            &live(CallScreen::Live {
                id: "v".into(),
                sound: true
            }),
            &none
        )
        .len(),
        1
    );
    for screen in [
        CallScreen::Live {
            id: "v".into(),
            sound: false,
        },
        CallScreen::Live {
            id: "w".into(),
            sound: true,
        },
        CallScreen::Paused {
            id: "v".into(),
            sound: true,
        },
    ] {
        assert!(plan.wanted("p", &live(screen), &none).is_empty());
    }
    assert!(
        Plan::new(
            "absent",
            plan.preference,
            plan.members.clone(),
            vec![],
            vec![]
        )
        .is_err()
    );
    plan.links[0].subscriber = "someone-else".into();
    assert!(Plan::new("me", plan.preference, plan.members, vec![], plan.links).is_err());
}

#[test]
fn unknown_and_older_clients_never_authorize_implicit_subscriptions() {
    let mut plan = Plan::default();
    let info = peer();
    let mut roster = Roster {
        catalog: Default::default(),
        local: "PA_me".into(),
        peers: BTreeMap::new(),
    };
    let people = BTreeMap::from([(info.identity.clone(), info.clone())]);
    assert!(plan.project(&info).tracks.is_empty());
    plan.legacy.push(info.identity.clone());
    assert_eq!(
        plan.routing(&people, &BTreeSet::new()),
        VoiceRouting::OlderParticipant
    );
    roster.update(vec![plan.project(&info)]);
    assert!(plan.forwarded(&people, &roster).subscriptions.is_empty());
    plan.preference = MediaPreference::Server;
    roster.update(vec![plan.project(&info)]);
    assert_eq!(plan.routing(&people, &BTreeSet::new()), VoiceRouting::Idle);
    let active = plan.forwarded(&people, &roster);
    assert_eq!(
        plan.routing(&people, &active.subscriptions),
        VoiceRouting::Server { capacity: false }
    );
    assert_eq!(
        plan.forwarded(&people, &roster).subscriptions,
        BTreeSet::from(["TR_mic".into()])
    );
}

#[test]
fn screen_audience_counts_each_watcher_once_across_direct_and_forwarded_routes() {
    let mut plan = plan();
    let people = ["me", "other", "listener"]
        .into_iter()
        .map(|name| {
            (
                name.into(),
                lk::ParticipantInfo {
                    sid: format!("PA_{name}"),
                    identity: name.into(),
                    ..Default::default()
                },
            )
        })
        .collect();
    let screen = CallScreen::Live {
        id: "v".into(),
        sound: true,
    };
    let audience = |plan: &Plan| plan.audience("p", &screen, &people).unwrap();
    let first = audience(&plan);
    assert_eq!(first.video, "v");
    assert_eq!(first.viewers, ["PA_me"]);
    assert_eq!(format!("{first:?}"), "ScreenAudience { count: 1 }");
    let mut other = plan.links[1].clone();
    other.subscriber = "other".into();
    other.route = MediaRoute::Capacity;
    plan.links.push(other.clone());
    assert_eq!(audience(&plan).viewers, ["PA_me", "PA_other"]);
    plan.links[1].route = MediaRoute::Requested;
    other.route = MediaRoute::Legacy;
    plan.links.push(other);
    assert_eq!(audience(&plan).viewers, ["PA_me", "PA_other"]);
    plan.links
        .retain(|link| matches!(link.source, PeerSource::Microphone));
    assert!(audience(&plan).viewers.is_empty());
}

#[test]
fn a_stale_layout_or_paused_video_cannot_replace_the_current_audience() {
    let mut plan = plan();
    let people = BTreeMap::new();
    let live = CallScreen::Live {
        id: "v".into(),
        sound: true,
    };
    for screen in [
        CallScreen::Off,
        CallScreen::Paused {
            id: "v".into(),
            sound: true,
        },
        CallScreen::Live {
            id: "new".into(),
            sound: true,
        },
    ] {
        assert!(plan.audience("p", &screen, &people).is_none());
    }
    plan.members[0].media.screen = CallScreen::Paused {
        id: "p/v".into(),
        sound: true,
    };
    assert!(plan.audience("p", &live, &people).is_none());
    plan.members.clear();
    assert!(plan.audience("p", &live, &people).is_none());
}
