//! Exercise the actual desktop frame loop without a window or OS notifications.
use super::*;
use crate::groups::{
    Connection, Drive, Groups, Shown,
    alert_fixture::{Desktop, Fixture, desktop, run_in_disposable_profile, until, wait},
    alerts::Monitor,
    group_config,
};
use crate::ui::testing::Bench;
use clarity_client::presence::{group_command, group_creator_key};
use clarity_identity::GroupAlerts;

struct Pair {
    fixture: Fixture,
    contexts: [egui::Context; 2],
    alerts: Vec<usize>,
}

fn page(groups: &Groups) -> Option<&Page> {
    match &groups.chats.open.as_ref()?.state {
        State::Ready { page, .. } => Some(page),
        State::Retry { error, .. } | State::Denied(error) => panic!("chat failed: {error:?}"),
        _ => None,
    }
}

fn no_conversation(groups: &Groups) -> bool {
    groups.chats.open.is_none() && groups.chats.kept.is_empty()
}

fn only_message(groups: &Groups) -> Option<&ChannelMessage> {
    let [message] = page(groups)?.messages.as_slice() else {
        return None;
    };
    Some(message)
}

impl Pair {
    // Observe the worker's preview cursor without giving the standby
    // desktop a frame to consume the actual alert mailbox.
    fn wait_without_frame(&mut self, unread: u32) {
        let Monitor::Standby(session) = &mut self.fixture.readers[1].0.alerts else {
            panic!("expected the linked desktop to be on standby");
        };
        let deadline = Instant::now() + Duration::from_secs(8);
        loop {
            if let Some(groups) = session.pending_roster()
                && groups
                    .iter()
                    .flat_map(|g| &g.channels)
                    .any(|c| c.id == self.fixture.channel_id && c.unread == Some(unread))
            {
                return;
            }
            assert!(
                Instant::now() < deadline,
                "missing standby update with {unread} unread"
            );
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn wait(
        &mut self,
        label: &str,
        focus_owner: bool,
        ready: impl Fn(&Groups, &Groups, &[usize]) -> bool,
    ) {
        let deadline = Instant::now() + Duration::from_secs(15);
        loop {
            let rt = self.fixture.runtime.handle();
            for (i, (groups, store)) in self.fixture.readers.iter_mut().enumerate() {
                let ctx = &self.contexts[i];
                let input = egui::RawInput {
                    focused: focus_owner && i == 0,
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1100., 1800.),
                    )),
                    ..Default::default()
                };
                let mut output = ctx.run_ui(input, |ui| {
                    let with = Drive {
                        store,
                        runtime: Some(rt),
                        shown: Shown::Groups,
                        keys: false,
                    };
                    groups.drive(ctx, with);
                    if groups.check_alerts(ctx, store, rt) {
                        self.alerts.push(i);
                    }
                    groups.page(ui, &crate::theme::Palette::clarity(), store);
                });
                output.textures_delta.clear();
            }
            let [(a, _), (b, _)] = &self.fixture.readers;
            if ready(a, b, &self.alerts) {
                return;
            }
            assert!(
                Instant::now() < deadline,
                "timed out during {label}, alert recipients {:?}",
                self.alerts
            );
            std::thread::sleep(Duration::from_millis(30));
        }
    }

    fn send(&self, command: GroupCommand) {
        self.fixture
            .runtime
            .block_on(group_command(self.fixture.sender.clone(), command))
            .unwrap();
    }

    fn post(&self, body: &str) {
        self.send(GroupCommand::PostMessage {
            group_id: self.fixture.group_id.clone(),
            channel_id: self.fixture.channel_id.clone(),
            body: body.into(),
            nonce: Uuid::new_v4().to_string(),
            reply_to: None,
        });
    }
}

#[test]
#[ignore = "requires a built clarity-server beside the test dependencies"]
fn linked_desktops_group_and_channel_mutes_do_not_replay_unread_posts() {
    use clarity_protocol::NotificationMode;
    if run_in_disposable_profile() {
        return;
    }
    let mut pair = Pair {
        fixture: Fixture::new(),
        contexts: Default::default(),
        alerts: vec![],
    };
    for ctx in &pair.contexts {
        crate::theme::install_fonts(ctx);
    }
    pair.fixture.readers[1].1.settings.group_alerts = GroupAlerts::Quiet;
    let group_id = pair.fixture.group_id.clone();
    let channel_id = pair.fixture.channel_id.clone();
    let key = (group_id.clone(), channel_id.clone());
    let count = |primary: &Groups| match &primary.alerts {
        Monitor::Following(_, counts) => counts.get(&key).map(|a| a.count),
        _ => None,
    };
    pair.wait("initial empty channel", false, |a, b, _| {
        a.loaded() && b.loaded() && count(a) == Some(0)
    });
    let local = |pair: &mut Pair, muted| {
        let (groups, store) = &mut pair.fixture.readers[0];
        groups.mute_group(&mut store.settings, &group_id, muted);
    };
    local(&mut pair, true);
    pair.post("muted on this computer");
    pair.wait("quiet baseline", false, |a, _, _| count(a) == Some(1));
    assert!(pair.alerts.is_empty());
    local(&mut pair, false);
    pair.post("audible again");
    pair.wait("group unmuted", false, |a, _, _| count(a) == Some(2));
    assert_eq!(pair.alerts, [0]);

    let mode = |pair: &Pair, mode| {
        let (_, owner) = &pair.fixture.readers[0];
        pair.fixture
            .runtime
            .block_on(group_command(
                group_config(owner).unwrap(),
                GroupCommand::SetNotifications {
                    group_id: group_id.clone(),
                    channel_id: channel_id.clone(),
                    mode,
                },
            ))
            .unwrap();
    };
    mode(&pair, NotificationMode::Muted);
    pair.wait("channel muted", false, |a, _, _| {
        matches!(a.alerts, Monitor::Following(..)) && count(a).is_none()
    });
    pair.post("channel muted");
    pair.wait("unread retained", false, |a, _, _| {
        a.roster().group(&group_id).is_some_and(|group| {
            group
                .channels
                .iter()
                .any(|ch| ch.id == channel_id && ch.unread == Some(3))
        })
    });
    mode(&pair, NotificationMode::All);
    pair.wait("channel resumes silently", false, |a, _, _| {
        count(a) == Some(3)
    });
    assert_eq!(pair.alerts, [0]);
    pair.post("new post");
    pair.wait("fresh alert", false, |a, _, _| count(a) == Some(4));
    assert_eq!(pair.alerts, [0, 0]);
}

#[test]
#[ignore = "requires a built clarity-server beside the test dependencies"]
fn linked_desktops_sync_chat_and_hand_off_alerts_before_revocation() {
    if run_in_disposable_profile() {
        return;
    }
    let mut pair = Pair {
        fixture: Fixture::new(),
        contexts: Default::default(),
        alerts: vec![],
    };
    for ctx in &pair.contexts {
        crate::theme::install_fonts(ctx);
    }
    let group_id = pair.fixture.group_id.clone();
    let channel_id = pair.fixture.channel_id.clone();
    pair.fixture.readers[1].1.settings.group_alerts = GroupAlerts::Quiet;
    pair.wait("rosters", false, |a, b, _| {
        matches!(a.alerts, Monitor::Following(..)) && a.loaded() && b.loaded()
    });
    pair.fixture.readers[1].1.settings.group_alerts = GroupAlerts::Enabled;
    for (groups, _) in &mut pair.fixture.readers {
        groups.open_channel(&group_id, &channel_id);
    }
    pair.wait("standby", false, |a, b, _| {
        matches!(b.alerts, Monitor::Standby(_))
            && [a, b]
                .iter()
                .all(|g| page(g).is_some_and(|p| p.messages.is_empty()))
    });
    let linked = &mut pair.fixture.readers[1].0.chats;
    linked.open.as_mut().unwrap().draft = "unsent".into();
    pair.post("first");
    pair.wait("unread and first alert", false, |a, b, alerts| {
        alerts == [0]
            && [a, b].into_iter().all(|g| {
                only_message(g).is_some_and(|m| m.body == "first" && m.unread == Some(true))
            })
    });
    pair.wait("linked read marker", true, |a, b, _| {
        [a, b]
            .iter()
            .all(|g| page(g).is_some_and(|p| p.messages.len() == 1 && p.first_unread().is_none()))
    });
    let message_id = only_message(&pair.fixture.readers[0].0).unwrap().id.clone();
    pair.send(GroupCommand::EditMessage {
        group_id: group_id.clone(),
        channel_id: channel_id.clone(),
        message_id: message_id.clone(),
        revision: 0,
        body: "edited".into(),
    });
    pair.wait("edit", false, |a, b, _| {
        [a, b].into_iter().all(|g| {
            only_message(g)
                .is_some_and(|m| m.id == message_id && m.body == "edited" && m.revision == Some(1))
        })
    });
    pair.send(GroupCommand::DeleteMessage {
        group_id,
        channel_id,
        message_id,
        revision: 1,
    });
    pair.wait("deletion", false, |a, b, _| {
        [a, b]
            .iter()
            .all(|g| page(g).is_some_and(|p| p.messages.is_empty()))
    });
    assert_eq!(pair.alerts, [0]);
    pair.fixture.readers[0].1.settings.group_alerts = GroupAlerts::Quiet;
    let (primary, store) = &mut pair.fixture.readers[0];
    assert!(!primary.check_alerts(&pair.contexts[0], store, pair.fixture.runtime.handle()));
    pair.wait_without_frame(0);
    pair.post("second");
    pair.wait_without_frame(1);
    pair.wait("first frame after handoff", false, |_, linked, alerts| {
        assert!(matches!(linked.alerts, Monitor::Following(..)));
        assert_eq!(alerts, [0, 1], "first post after handoff was lost");
        true
    });
    pair.wait("post after handoff", false, |a, b, alerts| {
        alerts == [0, 1]
            && [a, b]
                .into_iter()
                .all(|g| only_message(g).is_some_and(|m| m.body == "second"))
    });
    let [(_, owner), (linked, store)] = &pair.fixture.readers;
    assert_eq!(linked.chats.open.as_ref().unwrap().draft, "unsent");
    pair.fixture
        .runtime
        .block_on(group_command(
            group_config(owner).unwrap(),
            GroupCommand::RevokeDevice {
                public_key: group_creator_key(store.identity.as_ref().unwrap().public_key()),
            },
        ))
        .unwrap();
    // The server only closes the socket, which looks like any lost connection.
    // Connecting again by itself learns that access is gone, and then nothing
    // of the account may stay on this device.
    pair.wait("revocation", false, |a, b, _| {
        b.connection() == Connection::Refused
            && !matches!(b.alerts, Monitor::Following(..))
            && page(a).is_some()
    });
    let (linked, _) = &pair.fixture.readers[1];
    assert!(no_conversation(linked) && !linked.loaded() && linked.place().is_none());
    pair.fixture.readers[0].1.settings.group_alerts = GroupAlerts::Enabled;
    pair.wait("primary resumes without replay", false, |a, _, _| {
        matches!(&a.alerts, Monitor::Following(_, counts) if counts.values().any(|activity| activity.count == 1))
    });
    assert_eq!(pair.alerts, [0, 1]);
    pair.post("after revocation");
    pair.wait("primary only", false, |a, b, alerts| {
        assert!(no_conversation(b));
        assert!(!matches!(b.alerts, Monitor::Following(..)));
        alerts == [0, 1, 0] && page(a).is_some_and(|p| {
            matches!(p.messages.as_slice(), [first, last] if first.body == "second" && last.body == "after revocation")
        })
    });

    // A second connection reads one post while the friend sends another.
    // The total stays at two. A count-only alert monitor misses the post
    // when both changes land in one roster update.
    let (primary, owner) = &pair.fixture.readers[0];
    let through = page(primary).unwrap().messages[0].id.clone();
    pair.fixture
        .runtime
        .block_on(group_command(
            group_config(owner).unwrap(),
            GroupCommand::MarkRead {
                group_id: pair.fixture.group_id.clone(),
                channel_id: pair.fixture.channel_id.clone(),
                through,
            },
        ))
        .unwrap();
    pair.post("while reading");
    pair.wait("same unread count", false, |a, b, alerts| {
        assert!(no_conversation(b));
        alerts == [0, 1, 0, 0]
            && page(a).is_some_and(|p| {
                p.messages.len() == 3
                    && p.first_unread() == Some(1)
                    && p.messages[2].body == "while reading"
            })
    });
}

/// Files to send, in the profile of this test: a picture, and one that only has the name of one.
fn files_to_send() -> [std::path::PathBuf; 2] {
    let dir = std::path::PathBuf::from(std::env::var_os("CLARITY_CONFIG_DIR").unwrap());
    let [picture, broken] = ["lake.png", "broken.png"].map(|name| dir.join(name));
    let (width, height) = (640, 400);
    let file = std::fs::File::create(&picture).unwrap();
    let mut encoder = png::Encoder::new(file, width, height);
    encoder.set_color(png::ColorType::Rgba);
    let pixels = crate::demo_pictures::picture(width, height);
    let mut writer = encoder.write_header().unwrap();
    writer.write_image_data(&pixels).unwrap();
    std::fs::write(&broken, "no picture").unwrap();
    [picture, broken]
}

#[test]
#[ignore = "requires a built clarity-server beside the test dependencies"]
fn a_picture_goes_out_with_its_text_and_a_refused_file_gives_its_text_back() {
    const MESSAGE_BOX: &str = "Message #general";
    if run_in_disposable_profile() {
        return;
    }
    let [picture, broken] = files_to_send();
    let fixture = Fixture::new();
    let runtime = fixture.runtime.handle();
    let readers = fixture.readers;
    let [mut there, mut here] = readers.map(|reader| desktop(reader, runtime, Shown::Groups));
    for bench in [&mut here, &mut there] {
        until(bench, "a group", |bench| bench.state.groups.loaded());
        let groups = &mut bench.state.groups;
        groups.open_channel(&fixture.group_id, &fixture.channel_id);
        wait(bench, MESSAGE_BOX);
    }
    let send = |bench: &mut Bench<Desktop>, file: &std::path::Path, text: &str| {
        let chat = bench.state.groups.chats.open.as_mut().unwrap();
        chat.files.choose(file);
        wait(bench, "Remove file");
        bench.write(text);
        bench.step(vec![]);
        assert_eq!(bench.get(MESSAGE_BOX).value.as_deref(), Some(text));
        bench.key(egui::Key::Enter);
    };
    send(&mut here, &picture, "The lake this morning.");
    for bench in [&mut here, &mut there] {
        let shows = |bench: &Bench<Desktop>, size: [f32; 2]| {
            let mut boxes = bench.boxes().into_iter();
            boxes.any(|shape| shape.brush.is_some() && shape.rect.size() == size.into())
        };
        // The small one comes by itself, and the original when somebody opens it.
        wait(bench, "Open lake.png");
        assert!(bench.has("The lake this morning."));
        until(bench, "the picture", |bench| shows(bench, [384.0, 240.0]));
        bench.click("Open lake.png");
        until(bench, "the original", |bench| shows(bench, [640.0, 400.0]));
        bench.click("Close");
        until(bench, "the conversation", |bench| !bench.has("Close"));
    }
    assert!(!here.has("Remove file"));
    send(&mut here, &broken, "And the list.");
    wait(
        &mut here,
        "The server can't read this file. Try another one.",
    );
    here.click("Remove file");
    here.step(vec![]);
    let text = here.get(MESSAGE_BOX).value.as_deref();
    assert_eq!(text, Some("And the list."));
}

#[test]
#[ignore = "requires a built clarity-server beside the test dependencies"]
fn a_pasted_screenshot_reaches_the_other_person_only_after_send() {
    if run_in_disposable_profile() {
        return;
    }
    let fixture = Fixture::new();
    let runtime = fixture.runtime.handle();
    let [owner, _] = fixture.readers;
    let friend = |command| {
        runtime
            .block_on(group_command(fixture.sender.clone(), command))
            .unwrap()
    };
    friend(GroupCommand::RequestDirect {
        group_id: fixture.group_id,
        code: owner.1.identity.as_ref().unwrap().friend_code(),
    });
    let mut here = desktop(owner, runtime, Shown::Groups);
    until(&mut here, "the request", |b| {
        !b.state.groups.directs().is_empty()
    });
    let id = here.state.groups.directs()[0].group.clone();
    here.state.groups.open_direct(&id);
    wait(&mut here, "Accept");
    here.click("Accept");
    wait(&mut here, "Message Friend");
    let channel = here
        .state
        .groups
        .chats
        .open
        .as_ref()
        .unwrap()
        .channel
        .clone();
    let history = || {
        let GroupReply::Messages { messages, .. } = friend(GroupCommand::History {
            group_id: id.clone(),
            channel_id: channel.clone(),
            before: None,
        }) else {
            panic!("no history")
        };
        messages
    };
    let pixels = crate::demo_pictures::picture(640, 400);
    files::Files::copy_picture(
        &here.ctx,
        arboard::ImageData {
            width: 640,
            height: 400,
            bytes: pixels.clone().into(),
        },
    );
    // egui-winit consumes the press and has no text to put in a Paste event.
    here.step(vec![egui::Event::Key {
        key: egui::Key::V,
        physical_key: Some(egui::Key::V),
        pressed: false,
        repeat: false,
        modifiers: egui::Modifiers::COMMAND,
    }]);
    until(&mut here, "the preview", |b| {
        b.state
            .groups
            .chats
            .open
            .as_ref()
            .unwrap()
            .files
            .chosen()
            .is_some()
    });
    assert!(history().is_empty());
    here.click("Send");
    wait(&mut here, "Open Pasted image.png");
    let messages = history();
    let [message] = messages.as_slice() else {
        panic!("expected a single picture")
    };
    assert!(files::wordless(message));
    let reader = clarity_client::presence::FileClient {
        config: fixture.sender,
        primary: None,
        group_id: id,
        channel_id: channel,
    };
    let bytes = runtime
        .block_on(reader.fetch(
            &message.id,
            message.attachment.as_ref().unwrap(),
            false,
            &|_| {},
        ))
        .unwrap();
    let received = image::load_from_memory(&bytes).unwrap().into_rgba8();
    assert_eq!(received.dimensions(), (640, 400));
    assert!(received.as_raw() == &pixels);
}

#[test]
#[ignore = "requires a built clarity-server beside the test dependencies"]
fn a_voice_message_is_recorded_on_one_desktop_and_heard_on_another() {
    use clarity_client::clip::PlayerState;
    if run_in_disposable_profile() {
        return;
    }
    let mut pair = Pair {
        fixture: Fixture::new(),
        contexts: Default::default(),
        alerts: vec![],
    };
    for ctx in &pair.contexts {
        crate::theme::install_fonts(ctx);
    }
    let group_id = pair.fixture.group_id.clone();
    let channel_id = pair.fixture.channel_id.clone();
    pair.wait("rosters", false, |a, b, _| a.loaded() && b.loaded());
    for (groups, _) in &mut pair.fixture.readers {
        groups.open_channel(&group_id, &channel_id);
    }
    pair.wait("an empty page", false, |a, b, _| {
        [a, b]
            .iter()
            .all(|g| page(g).is_some_and(|p| p.messages.is_empty()))
    });
    pair.post("What do you think?");
    pair.wait("the question", false, |a, b, _| {
        [a, b].iter().all(|g| only_message(g).is_some())
    });
    let ctx = pair.contexts[0].clone();
    let chat = |pair: &mut Pair, i: usize, act: &dyn Fn(&mut Conversation, &ChannelMessage)| {
        let chat = pair.fixture.readers[i].0.chats.open.as_mut().unwrap();
        let last = chat.state.page().unwrap().messages.last().unwrap().clone();
        act(chat, &last);
    };
    chat(&mut pair, 0, &|chat, question| {
        chat.reply.select(question);
        chat.draft = "later".into();
        chat.files.voice(&ctx);
    });
    // It goes out as soon as there is enough of it.
    let deadline = Instant::now() + Duration::from_secs(20);
    while pair.fixture.readers[0].0.chats.hear() {
        chat(&mut pair, 0, &|chat, _| chat.files.send_voice());
        pair.wait("the recorder", false, |_, _, _| true);
        assert!(Instant::now() < deadline);
    }
    pair.wait("the voice message", false, |a, b, _| {
        [a, b].iter().all(|g| {
            page(g).is_some_and(|p| {
                p.messages.len() == 2
                    && files::wordless(&p.messages[1])
                    && p.messages[1].reply.is_some()
                    && matches!(&p.messages[1].media, Some(clarity_protocol::Media::Available {
                        milliseconds: 500.., waveform: Some(bars), .. }) if !bars.is_empty())
            })
        })
    });
    chat(&mut pair, 0, &|chat, _| {
        assert_eq!(chat.draft, "later");
        assert!(!chat.files.busy() && chat.reply.answered().is_none());
    });
    let id = page(&pair.fixture.readers[0].0).unwrap().messages[1]
        .id
        .clone();
    chat(&mut pair, 1, &|chat, voice| {
        chat.files.ask(voice, files::Want::Play);
    });
    pair.wait("its sound", false, |_, b, _| {
        let player = b.playing.player(&id);
        player.is_some_and(|player| player.state() == PlayerState::Ended)
    });
    let own = group_config(&pair.fixture.readers[0].1).unwrap();
    let delete = GroupCommand::DeleteMessage {
        group_id,
        channel_id,
        message_id: id.clone(),
        revision: 0,
    };
    let deleted = pair.fixture.runtime.block_on(group_command(own, delete));
    deleted.unwrap();
    pair.wait("deletion", false, |_, b, _| b.playing.player(&id).is_none());
}
