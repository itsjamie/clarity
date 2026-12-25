//! What an open conversation learns at once, over real sockets. The store
//! tests cover who may know about which change.
use super::{
    group_load::enroll,
    profiles::{next_text, pushed},
    *,
};
use clarity_protocol::{ChannelMessage, Reaction};
use std::time::Duration;

const FOX: &str = "\u{1f98a}";
const TEA: &str = "\u{1f375}";

struct Chat {
    group_id: String,
    channel_id: String,
}

impl Chat {
    fn post(&self, body: &str) -> Cmd {
        Cmd::PostMessage {
            group_id: self.group_id.clone(),
            channel_id: self.channel_id.clone(),
            body: body.into(),
            nonce: uuid::Uuid::new_v4().to_string(),
            reply_to: None,
        }
    }
    fn react(&self, message_id: &str, emoji: &str, active: bool) -> Cmd {
        Cmd::React {
            group_id: self.group_id.clone(),
            channel_id: self.channel_id.clone(),
            message_id: message_id.into(),
            emoji: emoji.into(),
            active,
            before: None,
            query: None,
        }
    }
    fn mark(&self, message_id: &str) -> Cmd {
        Cmd::MarkRead {
            group_id: self.group_id.clone(),
            channel_id: self.channel_id.clone(),
            through: message_id.into(),
        }
    }
    fn history(&self) -> Cmd {
        Cmd::History {
            group_id: self.group_id.clone(),
            channel_id: self.channel_id.clone(),
            before: None,
        }
    }
    /// The channel in a roster.
    fn find<'a>(&self, groups: &'a [GroupSnapshot]) -> &'a clarity_protocol::GroupChannel {
        let mut channels = groups.iter().flat_map(|g| &g.channels);
        channels.find(|c| c.id == self.channel_id).unwrap()
    }
}

async fn page(socket: &mut ClientWebSocket, command: Cmd) -> (Vec<ChannelMessage>, Option<u32>) {
    let GroupReply::Messages {
        messages, activity, ..
    } = run(socket, command).await.unwrap()
    else {
        panic!()
    };
    (messages, activity)
}

/// The id of the message that was just written.
async fn say(socket: &mut ClientWebSocket, chat: &Chat, body: &str) -> String {
    page(socket, chat.post(body)).await.0.pop().unwrap().id
}

async fn follow(server: &TestServer, who: &Identity, alerts: bool) -> ClientWebSocket {
    let query = "?watch=roster&archives=1";
    let mut socket = hello_with(server, who, IDENTITY_CONTEXT_GROUPS, query, alerts).await;
    let ready = recv(&mut socket).await;
    assert!(matches!(ready, PresenceServerMessage::Ready { .. }));
    socket
}

async fn stays_quiet(socket: &mut ClientWebSocket, why: &str) {
    let quiet = Duration::from_millis(1500);
    let push = tokio::time::timeout(quiet, next_text(socket)).await;
    assert!(push.is_err(), "{why}");
}

#[tokio::test]
async fn a_change_is_pushed_once_with_the_number_of_the_page_that_shows_it() {
    let people = [Identity::new(), Identity::new()];
    let (server, state) = start(":memory:".as_ref(), &people[0]).await;
    let (mut clients, group_id, channel_id) = enroll(&server, &people).await;
    let chat = Chat {
        group_id,
        channel_id,
    };
    let friend = &mut clients[1];
    let mut watching = follow(&server, &people[0], false).await;
    let mut alerts = follow(&server, &people[0], true).await;
    assert_eq!(chat.find(&list(&mut alerts).await).activity, None);
    let start = chat.find(&list(&mut watching).await).activity.unwrap();
    assert_eq!(
        page(&mut watching, chat.history()).await,
        (vec![], Some(start))
    );
    let id = say(friend, &chat, "Friday").await;
    // The alert socket is for new messages only.
    for socket in [&mut watching, &mut alerts] {
        assert_eq!(chat.find(&pushed(socket).await).unread, Some(1));
    }
    let edit = Cmd::EditMessage {
        group_id: chat.group_id.clone(),
        channel_id: chat.channel_id.clone(),
        message_id: id.clone(),
        revision: 0,
        body: "Saturday".into(),
    };
    let old = Cmd::SetReaction {
        group_id: chat.group_id.clone(),
        channel_id: chat.channel_id.clone(),
        message_id: id.clone(),
        revision: 0,
        reaction: Reaction::Like,
        active: true,
        before: None,
        query: None,
    };
    let steps = [
        chat.react(&id, FOX, true),
        edit,
        old,
        chat.react(&id, FOX, false),
    ];
    for (step, command) in (2..).zip(steps) {
        // Doing the same again must not wake anyone.
        let (shown, _) = page(friend, command.clone()).await;
        page(friend, command).await;
        let number = Some(start.wrapping_add(step));
        assert_eq!(chat.find(&pushed(&mut watching).await).activity, number);
        let (messages, read_at) = page(&mut watching, chat.history()).await;
        assert_eq!(read_at, number);
        assert_eq!(messages[0].body, shown[0].body);
        assert_eq!(messages[0].emoji_reactions, shown[0].emoji_reactions);
    }
    stays_quiet(&mut watching, "nothing new was pushed").await;
    stays_quiet(&mut alerts, "a reaction woke the alerts").await;
    state.lifecycle.stop();
    state.shutdown_presence().await;
}

#[tokio::test]
async fn a_block_never_announces_itself_to_the_blocked_person() {
    let people = [Identity::new(), Identity::new(), Identity::new()];
    let (server, state) = start(":memory:".as_ref(), &people[0]).await;
    let (mut clients, group_id, channel_id) = enroll(&server, &people).await;
    let chat = Chat {
        group_id,
        channel_id,
    };
    let [owner, friend, other] = &mut clients[..] else {
        panic!()
    };
    // The other person has reacted, and the friend has read everything.
    let id = say(owner, &chat, "Friday").await;
    page(other, chat.react(&id, TEA, true)).await;
    page(friend, chat.mark(&id)).await;
    let mut blocked = follow(&server, &people[1], false).await;
    let mut blocker = follow(&server, &people[2], false).await;
    let start = chat.find(&list(&mut blocked).await).activity.unwrap();
    let own = chat.find(&list(&mut blocker).await).activity.unwrap();
    let code = people[1].code();
    run(other, Cmd::Block { code: code.clone() }).await.unwrap();
    // Their own page is another one now.
    let groups = pushed(&mut blocker).await;
    assert_eq!(chat.find(&groups).activity, Some(own.wrapping_add(1)));
    stays_quiet(&mut blocked, "the block was pushed").await;
    page(other, chat.react(&id, FOX, true)).await;
    stays_quiet(&mut blocked, "a hidden reaction was pushed").await;
    run(other, Cmd::Unblock { code }).await.unwrap();
    stays_quiet(&mut blocked, "the end of the block was pushed").await;
    let groups = list(&mut blocked).await;
    assert_eq!(chat.find(&groups).activity, Some(start));
    page(owner, chat.react(&id, FOX, true)).await;
    let groups = pushed(&mut blocked).await;
    assert_eq!(chat.find(&groups).activity, Some(start.wrapping_add(1)));
    state.lifecycle.stop();
    state.shutdown_presence().await;
}

#[tokio::test]
async fn new_messages_reach_a_device_whose_unread_count_does_not_move() {
    let people = [Identity::new(), Identity::new()];
    let (server, state) = start(":memory:".as_ref(), &people[0]).await;
    let (mut clients, group_id, channel_id) = enroll(&server, &people).await;
    let chat = Chat {
        group_id,
        channel_id,
    };
    let device = Identity::new();
    let public_key = device.public_key_b64();
    let link = Cmd::LinkDevice { public_key };
    run(&mut clients[1], link).await.unwrap();
    let mut phone = login(&server, &device).await;
    let account = Some(people[1].public_key_b64());
    let mut computer = follow(&server, &people[1], false).await;
    let start = chat.find(&list(&mut computer).await).activity.unwrap();
    // One's own message on another device is never unread.
    run_as(&mut phone, chat.post("from my phone"), account.clone())
        .await
        .unwrap();
    let groups = pushed(&mut computer).await;
    let channel = chat.find(&groups);
    assert_eq!(channel.unread, Some(0));
    assert_eq!(channel.activity, Some(start.wrapping_add(1)));
    // A message that was read on the phone before the next push.
    let id = say(&mut clients[0], &chat, "hello").await;
    run_as(&mut phone, chat.mark(&id), account).await.unwrap();
    let mut channel = chat.find(&pushed(&mut computer).await).clone();
    if channel.unread != Some(0) {
        channel = chat.find(&pushed(&mut computer).await).clone();
    }
    assert_eq!(channel.unread, Some(0));
    assert_eq!(channel.activity, Some(start.wrapping_add(2)));
    state.lifecycle.stop();
    state.shutdown_presence().await;
}
