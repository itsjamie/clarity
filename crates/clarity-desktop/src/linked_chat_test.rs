//! Exercise the actual desktop frame loop without a window or OS notifications.
use super::*;
use crate::groups::{
    Groups, View,
    alert_fixture::{Fixture, run_in_disposable_profile},
    alerts::Monitor,
};
use clarity_client::presence::{group_command, group_creator_key};
use clarity_identity::GroupAlerts;

struct Pair {
    fixture: Fixture,
    contexts: [egui::Context; 2],
    alerts: Vec<usize>,
}

fn page(groups: &Groups) -> Option<&Page> {
    let Chat::Open(chat) = &groups.chat else {
        return None;
    };
    match &chat.state {
        State::Ready { page, .. } => Some(page),
        State::Retry { error, .. } | State::Denied(error) => panic!("chat failed: {error:?}"),
        _ => None,
    }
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
                    groups.logic(ctx, false);
                    if groups.check_alerts(ctx, store, rt) {
                        self.alerts.push(i);
                    }
                    groups.show(
                        ui,
                        &crate::theme::Palette::clarity(),
                        store,
                        Some(rt),
                        false,
                        None,
                    );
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
        matches!(a.alerts, Monitor::Following(..))
            && matches!(a.view, View::Roster { .. })
            && matches!(b.view, View::Roster { .. })
    });
    pair.fixture.readers[1].1.settings.group_alerts = GroupAlerts::Enabled;
    for (groups, _) in &mut pair.fixture.readers {
        groups.chat.focus(&group_id, &channel_id);
    }
    pair.wait("standby", false, |a, b, _| {
        matches!(b.alerts, Monitor::Standby(_))
            && [a, b]
                .iter()
                .all(|g| page(g).is_some_and(|p| p.messages.is_empty()))
    });
    let Chat::Open(linked) = &mut pair.fixture.readers[1].0.chat else {
        unreachable!()
    };
    linked.draft = "unsent".into();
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
    assert!(matches!(&linked.chat, Chat::Open(chat) if chat.draft == "unsent"));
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
    // The page is replaced at once, but the hidden chat keeps its draft.
    pair.wait("revocation", false, |a, b, _| {
        matches!(b.view, View::Failed(_))
            && !matches!(b.alerts, Monitor::Following(..))
            && page(a).is_some()
    });
    // Loading groups again learns that access is gone.
    pair.fixture.readers[1].0.view = View::Initial;
    pair.wait("refused reload", false, |a, b, _| {
        matches!(b.view, View::Failed(GroupError::Forbidden))
            && matches!(b.chat, Chat::Closed)
            && page(a).is_some()
    });
    pair.fixture.readers[0].1.settings.group_alerts = GroupAlerts::Enabled;
    pair.wait("primary resumes without replay", false, |a, _, _| {
        matches!(&a.alerts, Monitor::Following(_, counts) if counts.values().any(|activity| activity.count == 1))
    });
    assert_eq!(pair.alerts, [0, 1]);
    pair.post("after revocation");
    pair.wait("primary only", false, |a, b, alerts| {
        assert!(matches!(b.chat, Chat::Closed));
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
        assert!(matches!(b.chat, Chat::Closed));
        alerts == [0, 1, 0, 0]
            && page(a).is_some_and(|p| {
                p.messages.len() == 3
                    && p.first_unread() == Some(1)
                    && p.messages[2].body == "while reading"
            })
    });
}
