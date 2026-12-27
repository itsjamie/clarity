//! Pure notification decisions, then playback on the silent test device.
use super::*;
use clarity_client::{clip::PlayerProblem, voice::VoiceOutput};

#[test]
fn a_burst_plays_once_and_has_no_delayed_tail() {
    let now = Instant::now();
    let settings = Settings {
        notify_viewers: true,
        ..Settings::default()
    };
    let mut sounds = Sounds::<()>::default();
    assert!(sounds.request(Alert::Preview(Cue::Message), now).is_none());
    sounds.follow(false, &settings, now);
    let _first = sounds.request(Alert::Joined, now).unwrap();
    assert!(sounds.request(Alert::FirstFrame, now).is_none());
    sounds.follow(false, &settings, now);
    assert!(sounds.busy());
    sounds.answered(Some(()), &settings, now);
    sounds.playback_result(PlayerState::Ended);
    assert!(matches!(sounds, Sounds::Cooling { .. }));
    for alert in [
        Alert::Copied,
        Alert::Preview(Cue::Message),
        Alert::FirstFrame,
    ] {
        assert!(sounds.request(alert, now + SEPARATION).is_none());
    }
    sounds.follow(false, &settings, now + BETWEEN - Duration::from_millis(1));
    assert!(sounds.busy());
    sounds.follow(false, &settings, now + BETWEEN);
    assert!(matches!(sounds, Sounds::Ready));
    assert!(sounds.request(Alert::FirstFrame, now + BETWEEN).is_some());
}

#[test]
fn a_confirmation_or_call_join_cannot_hide_the_first_viewer() {
    let now = Instant::now();
    let settings = Settings::default();
    let id = uuid::Uuid::new_v4();
    for (before, watch) in [
        (Alert::Copied, Alert::RoomViewer(AudienceChange::Started)),
        (
            Alert::Call(id, CallEvent::Joined),
            Alert::Call(id, CallEvent::Viewer(AudienceChange::Started)),
        ),
    ] {
        let mut sounds = Sounds::<()>::Ready;
        let original = sounds.request(before, now).unwrap();
        let _viewer = sounds.request(watch, now).unwrap();
        assert!(original.reply.is_closed());
        sounds.answered(Some(()), &settings, now);
        sounds.playback_result(PlayerState::Ended);
        assert!(sounds.request(watch, now + SEPARATION).is_none());
        let _confirmation = sounds.request(before, now + BETWEEN).unwrap();
        sounds.answered(Some(()), &settings, now + BETWEEN);
        let finished = now + BETWEEN + Duration::from_millis(1200);
        sounds.playback_result(PlayerState::Ended);
        assert!(sounds.request(watch, finished).is_some());
        assert!(!watch.takes_priority_over(Alert::Preview(Cue::Message)));
        assert!(!Alert::Preview(Cue::Watch).takes_priority_over(before));
    }
}

#[test]
fn a_priority_alert_cannot_cut_off_a_longer_melody() {
    let now = Instant::now();
    let mut sounds = Sounds::<()>::Ready;
    let _live = sounds.request(Alert::FriendLive, now).unwrap();
    sounds.answered(Some(()), &Settings::default(), now);
    for state in [PlayerState::Waiting { plays: true }, PlayerState::Playing] {
        sounds.playback_result(state);
        assert!(sounds.request(Alert::Failed, now + SEPARATION).is_none());
        assert!(matches!(sounds, Sounds::Playing { .. }));
    }
    let end = now + Duration::from_millis(1300);
    sounds.playback_result(PlayerState::Ended);
    assert!(sounds.request(Alert::Copied, end).is_none());
    assert!(sounds.request(Alert::Failed, end).is_some());
}

#[test]
fn a_failed_automatic_player_keeps_the_minimum_spacing_and_expires() {
    let now = Instant::now();
    let mut sounds = Sounds::<()>::Ready;
    let _copy = sounds.request(Alert::Copied, now).unwrap();
    sounds.answered(Some(()), &Settings::default(), now);
    sounds.playback_result(PlayerState::Failed(PlayerProblem::NoSpeakers));
    let earliest = now + SEPARATION;
    assert!(matches!(sounds, Sounds::Cooling { .. }));
    assert!(
        sounds
            .request(Alert::Failed, earliest - Duration::from_millis(1))
            .is_none()
    );
    assert!(sounds.request(Alert::Failed, earliest).is_some());
    sounds.answered(Some(()), &Settings::default(), earliest);
    sounds.follow(false, &Settings::default(), earliest + BETWEEN);
    assert!(matches!(sounds, Sounds::Ready));
}

#[test]
fn cooling_down_still_respects_room_changes_speakers_and_mute() {
    let now = Instant::now();
    let cooling = || {
        let mut sounds = Sounds::<()>::Ready;
        let _copy = sounds.request(Alert::Copied, now).unwrap();
        sounds.answered(Some(()), &Settings::default(), now);
        sounds.playback_result(PlayerState::Ended);
        sounds
    };
    let mut sounds = cooling();
    sounds.room_changed();
    assert!(matches!(sounds, Sounds::Ready));
    let mut sounds = cooling();
    sounds.follow(true, &Settings::default(), now);
    assert!(matches!(sounds, Sounds::Silent));
    let mut sounds = cooling();
    let mut settings = Settings::default();
    settings.audio.speakers = Some(SoundDevice {
        id: "2".into(),
        name: "Headphones".into(),
    });
    sounds.follow(false, &settings, now);
    assert!(matches!(sounds, Sounds::Ready));
}

#[test]
fn each_category_is_independent_and_can_cancel_its_own_pending_sound() {
    let now = Instant::now();
    let id = uuid::Uuid::new_v4();
    let mut settings = Settings {
        group_alerts: GroupAlerts::Enabled,
        ..Default::default()
    };
    let messages = Alert::Notice(Notice::Messages);
    let chat = Alert::Notice(Notice::RoomChat);
    let room = Alert::RoomViewer(AudienceChange::Started);
    let viewer = Alert::Call(id, CallEvent::Viewer(AudienceChange::Stopped));
    let caller = Alert::Call(id, CallEvent::Joined);
    let share = Alert::Call(id, CallEvent::Sharing);
    let mut sounds = Sounds::<()>::Ready;
    for event in [messages, chat, room, viewer, caller, share] {
        assert!(event.wanted(&settings));
    }
    let pending = sounds.request(chat, now).unwrap();
    settings.notification_rules.room_chat = false;
    sounds.follow(false, &settings, now);
    assert!(pending.reply.is_closed());
    assert!(messages.wanted(&settings));
    settings.notification_rules.message_sound = false;
    assert!(!messages.wanted(&settings));
    assert!(room.wanted(&settings));
    let pending = sounds.request(room, now).unwrap();
    settings.notification_rules.audience = false;
    sounds.follow(false, &settings, now);
    assert!(pending.reply.is_closed());
    assert!(!viewer.wanted(&settings));
    assert!(caller.wanted(&settings));
    settings.notification_rules.call_members = false;
    assert!(!caller.wanted(&settings));
    assert!(share.wanted(&settings));
    settings.notification_rules.shared_screens = false;
    assert!(!share.wanted(&settings));
    assert!(Alert::Notice(Notice::Request).wanted(&settings));
}

#[test]
fn a_new_notice_after_a_sleep_does_not_need_an_extra_frame() {
    let now = Instant::now();
    let mut sounds = Sounds::<()>::Ready;
    let old = sounds.request(Alert::Copied, now).unwrap();
    let _current = sounds.request(Alert::Failed, now + FRESH).unwrap();
    assert!(old.reply.is_closed());
    sounds.answered(Some(()), &Settings::default(), now + FRESH);
    assert!(
        sounds
            .request(Alert::Copied, now + FRESH + BETWEEN)
            .is_some()
    );
}

#[test]
fn a_refused_notice_never_starts_the_player() {
    let mut sounds = Sounds::<()>::Ready;
    let request = sounds.request(Alert::FirstFrame, Instant::now()).unwrap();
    request.delivered(false, &egui::Context::default());
    let Sounds::Waiting { answer, .. } = &mut sounds else {
        unreachable!()
    };
    assert!(matches!(answer.try_recv(), Err(TryRecvError::Closed)));
}

#[test]
fn a_late_answer_cannot_play_for_a_new_request() {
    let now = Instant::now();
    let settings = Settings::default();
    let mut sounds = Sounds::<()>::Ready;
    let alert = Alert::Notice(Notice::Request);
    let stale = sounds.request(alert, now).unwrap();
    sounds.follow(false, &settings, now + FRESH);
    let current = sounds.request(alert, now + FRESH).unwrap();
    assert!(stale.reply.is_closed());
    assert!(!current.reply.is_closed());
    sounds.answered(None, &settings, now + FRESH);
    assert!(matches!(sounds, Sounds::Ready));
    assert!(current.reply.is_closed());
}

#[test]
fn replacing_a_room_cancels_its_doorbell_but_keeps_an_unrelated_message() {
    let now = Instant::now();
    let mut sounds = Sounds::<()>::Ready;
    let request = sounds.request(Alert::Notice(Notice::Request), now).unwrap();
    sounds.room_changed();
    assert!(request.reply.is_closed());
    let _joined = sounds.request(Alert::Joined, now).unwrap();
    sounds.answered(Some(()), &Settings::default(), now);
    sounds.room_changed();
    assert!(matches!(sounds, Sounds::Ready));
    let unrelated = sounds
        .request(Alert::Notice(Notice::Messages), now)
        .unwrap();
    sounds.room_changed();
    assert!(!unrelated.reply.is_closed());
    sounds.messages_changed();
    assert!(unrelated.reply.is_closed());
}

#[test]
fn muting_retires_a_pending_or_playing_sound_and_resuming_never_replays_it() {
    let now = Instant::now();
    let settings = Settings::default();
    let mut sounds = Sounds::<()>::Ready;
    for playing in [false, true] {
        let pending = sounds.request(Alert::Preview(Cue::Message), now).unwrap();
        if playing {
            sounds.answered(Some(()), &settings, now);
        }
        sounds.follow(true, &settings, now);
        assert!(matches!(sounds, Sounds::Silent));
        assert!(pending.reply.is_closed());
        assert!(sounds.request(Alert::Copied, now).is_none());
        sounds.follow(false, &settings, now);
        assert!(matches!(sounds, Sounds::Ready));
    }
}

#[test]
fn a_pause_during_delivery_only_silences_message_sounds() {
    let now = Instant::now();
    let mut settings = Settings {
        group_alerts: GroupAlerts::Enabled,
        ..Settings::default()
    };
    let mut sounds = Sounds::<()>::Ready;
    let messages = Alert::Notice(Notice::Messages);
    assert!(messages.wanted(&settings));
    let pending = sounds.request(messages, now).unwrap();
    settings.group_alerts = GroupAlerts::Quiet;
    sounds.follow(false, &settings, now);
    assert!(pending.reply.is_closed());
    assert!(Alert::Notice(Notice::Request).wanted(&settings));
    settings.group_alerts = GroupAlerts::Off;
    assert!(!messages.wanted(&settings));
    for alert in [Alert::Joined, Alert::Left, Alert::FriendLive] {
        assert!(!alert.wanted(&settings));
    }
    settings.notify_viewers = true;
    settings.notify_favorites = true;
    settings.notify_first_frame = false;
    settings.notify_requests = false;
    for alert in [Alert::Joined, Alert::Left, Alert::FriendLive] {
        assert!(alert.wanted(&settings));
    }
    assert!(!Alert::FirstFrame.wanted(&settings));
    assert!(!Alert::Notice(Notice::Request).wanted(&settings));
}

#[test]
fn a_change_of_speakers_retires_the_sound() {
    let now = Instant::now();
    let mut settings = Settings::default();
    let mut sounds = Sounds::<()>::Ready;
    let _request = sounds.request(Alert::Copied, now).unwrap();
    sounds.answered(Some(()), &settings, now);
    settings.audio.speakers = Some(SoundDevice {
        id: "1".into(),
        name: "Desk".into(),
    });
    sounds.follow(false, &settings, now);
    assert!(matches!(sounds, Sounds::Ready));
}

#[test]
fn only_a_preview_can_wait_for_a_first_run_plugin_scan() {
    let now = Instant::now();
    let settings = Settings::default();
    let mut sounds = Sounds::<()>::Ready;
    let automatic = sounds.request(Alert::Copied, now).unwrap();
    sounds.follow(false, &settings, now + Duration::from_secs(1));
    assert!(automatic.reply.is_closed());
    assert!(matches!(sounds, Sounds::Ready));

    let now = now + Duration::from_secs(1);
    let preview = sounds.request(Alert::Preview(Cue::Ready), now).unwrap();
    let loaded = now + Duration::from_secs(7);
    sounds.follow(false, &settings, loaded);
    assert!(!preview.reply.is_closed());
    assert!(sounds.request(Alert::Failed, loaded).is_none());
    sounds.answered(Some(()), &settings, loaded);
    assert!(matches!(sounds, Sounds::Playing { .. }));
    sounds.playback_result(PlayerState::Ended);
    assert!(matches!(sounds, Sounds::Ready));
}

#[test]
fn changing_the_selection_cancels_only_the_pending_preview_and_its_error() {
    let now = Instant::now();
    let mut sounds = Sounds::<()>::Ready;
    let preview = Alert::Preview(Cue::Message);
    let pending = sounds.request(preview, now).unwrap();
    sounds.preview_changed();
    assert!(pending.reply.is_closed());
    assert!(matches!(sounds, Sounds::Ready));

    let _missing = sounds.request(preview, now).unwrap();
    sounds.answered(None, &Settings::default(), now);
    sounds.preview_changed();
    assert!(matches!(sounds, Sounds::Ready));

    let automatic = sounds.request(Alert::Copied, now).unwrap();
    sounds.preview_changed();
    assert!(!automatic.reply.is_closed());
    let _playing = sounds.request(preview, now + FRESH).unwrap();
    sounds.answered(Some(()), &Settings::default(), now + FRESH);
    sounds.preview_changed();
    assert!(matches!(sounds, Sounds::Playing { .. }));
}

#[test]
fn only_an_explicit_preview_reports_a_problem_and_always_allows_retry() {
    let now = Instant::now();
    let settings = Settings::default();
    let mut sounds = Sounds::<()>::Ready;
    let pending = sounds.request(Alert::Preview(Cue::Message), now).unwrap();
    sounds.follow(false, &settings, now + PREVIEW_LOAD);
    assert!(pending.reply.is_closed());
    assert!(matches!(sounds, Sounds::PreviewFailed));
    let now = now + PREVIEW_LOAD;
    let _missing = sounds.request(Alert::Preview(Cue::Message), now).unwrap();
    sounds.answered(None, &settings, now);
    assert!(matches!(sounds, Sounds::PreviewFailed));
    let _unplugged = sounds.request(Alert::Preview(Cue::Message), now).unwrap();
    sounds.answered(Some(()), &settings, now);
    sounds.playback_result(PlayerState::Playing);
    assert!(sounds.busy());
    sounds.playback_result(PlayerState::Failed(PlayerProblem::NoSpeakers));
    assert!(matches!(sounds, Sounds::PreviewFailed));
    let _retry = sounds.request(Alert::Preview(Cue::Message), now).unwrap();
    sounds.answered(Some(()), &settings, now);
    sounds.follow(false, &settings, now + BETWEEN);
    assert!(matches!(sounds, Sounds::PreviewFailed));
    let now = now + BETWEEN;
    let _notice = sounds.request(Alert::Copied, now).unwrap();
    sounds.answered(None, &settings, now);
    assert!(matches!(sounds, Sounds::Ready));
}

#[test]
fn the_app_can_preview_again_as_soon_as_playback_finishes() {
    let profile = crate::groups::demo::Profile::new("sound");
    let mut state = AppState::new(profile.store);
    let groups = Groups::default();
    let ctx = egui::Context::default();
    assert!(Groups::notification_output(&state.store.settings.audio) == VoiceOutput::Test);
    play(&mut state, &groups, &ctx, Alert::Preview(Cue::Message));
    assert!(matches!(state.tray.sounds, Sounds::Waiting { .. }));
    let start = Instant::now();
    while state.tray.sounds.busy() {
        drive(&mut state, &groups, &ctx);
        assert!(start.elapsed() < PREVIEW_LOAD + BETWEEN + Duration::from_secs(1));
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(matches!(state.tray.sounds, Sounds::Ready));
    play(&mut state, &groups, &ctx, Alert::Preview(Cue::Message));
    assert!(state.tray.sounds.busy());
    state.store.settings.notification_sounds = NotificationSounds::Off;
    drive(&mut state, &groups, &ctx);
    assert!(matches!(state.tray.sounds, Sounds::Silent));
}

#[test]
fn windows_quiet_time_do_not_disturb_and_notification_blocks_stay_silent() {
    use windows::core::HRESULT;
    use windows_sys::Win32::Foundation::{E_ACCESSDENIED, E_NOINTERFACE, ERROR_NOT_FOUND};
    use windows_sys::Win32::UI::Shell::*;
    let open = Ok(ToastNotificationMode::Unrestricted);
    let on = Ok(NotificationSetting::Enabled);
    assert!(permitted(QUNS_ACCEPTS_NOTIFICATIONS, open, on));
    assert!(permitted(
        QUNS_ACCEPTS_NOTIFICATIONS,
        Err(HRESULT(E_NOINTERFACE)),
        Err(HRESULT::from_win32(ERROR_NOT_FOUND))
    ));
    let denied = HRESULT(E_ACCESSDENIED);
    assert!(!permitted(QUNS_ACCEPTS_NOTIFICATIONS, Err(denied), on));
    assert!(!permitted(QUNS_ACCEPTS_NOTIFICATIONS, open, Err(denied)));
    for busy in [
        QUNS_QUIET_TIME,
        QUNS_BUSY,
        QUNS_NOT_PRESENT,
        QUNS_PRESENTATION_MODE,
        QUNS_RUNNING_D3D_FULL_SCREEN,
    ] {
        assert!(!permitted(busy, open, on));
    }
    for mode in [
        ToastNotificationMode::PriorityOnly,
        ToastNotificationMode::AlarmsOnly,
    ] {
        assert!(!permitted(QUNS_ACCEPTS_NOTIFICATIONS, Ok(mode), on));
    }
    for setting in [
        NotificationSetting::DisabledForApplication,
        NotificationSetting::DisabledForUser,
        NotificationSetting::DisabledByGroupPolicy,
        NotificationSetting::DisabledByManifest,
    ] {
        assert!(!permitted(QUNS_ACCEPTS_NOTIFICATIONS, open, Ok(setting)));
    }
}

#[test]
fn arrivals_and_departures_are_distinct_from_a_message_or_a_request() {
    use crate::notice::Notice as N;
    use Alert::*;
    let id = uuid::Uuid::new_v4();
    for (alert, cue) in [
        (Notice(N::RoomChat), Cue::Message),
        (RoomViewer(AudienceChange::Started), Cue::Watch),
        (RoomViewer(AudienceChange::Stopped), Cue::Unwatch),
        (Call(id, CallEvent::Joined), Cue::Arrival),
        (Call(id, CallEvent::Left), Cue::Departure),
        (Call(id, CallEvent::Sharing), Cue::Live),
        (Call(id, CallEvent::ScreenEnded), Cue::Unwatch),
        (
            Call(id, CallEvent::Viewer(AudienceChange::Started)),
            Cue::Watch,
        ),
        (
            Call(id, CallEvent::Viewer(AudienceChange::Stopped)),
            Cue::Unwatch,
        ),
        (Notice(N::Messages), Cue::Message),
        (Preview(Cue::Message), Cue::Message),
        (Notice(N::Request), Cue::Request),
        (Joined, Cue::Arrival),
        (FriendLive, Cue::Live),
        (FirstFrame, Cue::Watch),
        (Copied, Cue::Ready),
        (Notice(N::Recorded), Cue::Ready),
        (Left, Cue::Departure),
        (Failed, Cue::Attention),
        (Notice(N::SourceGone), Cue::Attention),
        (Notice(N::ShareEnded), Cue::Attention),
        (Notice(N::NotRecorded), Cue::Attention),
    ] {
        assert_eq!(alert.cue(), cue);
    }
}

#[test]
fn every_embedded_sound_plays_to_the_end_on_the_silent_test_output() {
    let output = Groups::notification_output(&Default::default());
    assert!(output == VoiceOutput::Test);
    for (cue, _) in Cue::CHOICES {
        let clip = cue.read().expect("a playable WebM");
        assert!(clip.has_sound() && clip.size().is_none());
        // Allow the melody to resolve and leave time for output startup
        // before the two-second playback deadline.
        assert!(
            (700..=1400).contains(&clip.length().as_millis()),
            "{cue:?} lasts {:?}",
            clip.length()
        );
        let player = Player::new(clip, output.clone(), FrameSink::default(), || {});
        player.play();
        let start = Instant::now();
        loop {
            match player.state() {
                PlayerState::Ended => break,
                PlayerState::Failed(why) => panic!("{cue:?}: {why}"),
                _ => assert!(start.elapsed() < Duration::from_secs(10), "{cue:?}"),
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}
