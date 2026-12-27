//! Groups without a server. Debug builds draw every page from this, and tests
//! answer commands by hand. Both go through the transitions that a real
//! connection uses, so nothing here can show a state the app never has.
use super::{
    group_voice::{Port, Posed},
    linking::Problem,
    private::{Content, Page},
    *,
};
use crate::demo_pictures::{document, frame, picture, sources};
use crate::share_picker::{DEMO_DISPLAY, DEMO_WINDOW};
use clarity_client::{
    FrameSink, SharingGap, SharingPart, VideoCodecId,
    presence::{Previewed, Redeemed},
    voice::{
        RemoteMic, RemoteScreen, ScreenQuality, ScreenStats, ShareNotice, ShareStatus, VoiceEvent,
        VoicePeer,
    },
};
use clarity_protocol::{
    Attachment, ChannelKind, ChannelMessage, DeviceLink, DeviceName, DirectConversation,
    DirectState, EmojiReaction, FileKind, GroupChannel, GroupInvite, GroupMember, GroupRole,
    InvitationPreview, NotificationMode, ReplyPreview, SharedName,
};
use std::time::Duration;

pub(super) const MINUTE: u64 = 60;
pub(super) const HOUR: u64 = 60 * MINUTE;
pub(super) const DAY: u64 = 24 * HOUR;

/// When somebody speaks who shall still do so in any screenshot.
fn long() -> Instant {
    Instant::now() + Duration::from_secs(HOUR)
}

/// Somebody in the demo. The key behind the code is made up.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Person {
    Mara,
    Dan,
    Priya,
    Tomas,
    Ren,
    Jules,
    Ade,
    Noor,
    Maximilian,
    Sofia,
    Ben,
}

impl Person {
    pub fn name(self) -> &'static str {
        match self {
            Self::Mara => "Mara Kovács",
            Self::Dan => "Dan Reyes",
            Self::Priya => "Priya Nair",
            Self::Tomas => "Tomás Ito",
            Self::Ren => "Ren Aoki",
            Self::Jules => "Jules Martin",
            Self::Ade => "Ade Okafor",
            Self::Noor => "Noor Haddad",
            // As long as a name can be.
            Self::Maximilian => "Maximilian Featherstonehaugh-Wriothesley",
            Self::Sofia => "Sofia Lindqvist",
            Self::Ben => "Ben Carter",
        }
    }

    pub fn code(self) -> String {
        clarity_protocol::code::encode(&[self as u8 + 1; 32])
    }

    fn member(self, role: GroupRole, online: bool) -> GroupMember {
        GroupMember {
            code: self.code(),
            name: Some(self.name().into()),
            role,
            blocked: false,
            online,
            voice_channel_id: None,
        }
    }

    fn shared(self) -> SharedName {
        SharedName {
            code: self.code(),
            name: self.name().into(),
        }
    }
}

/// More people, for long lists.
const MANY: [&str; 24] = [
    "Aisha Bello",
    "Bram de Wit",
    "Chiara Rossi",
    "Diego Fuentes",
    "Elif Kaya",
    "Finn Larsen",
    "Grace Mensah",
    "Hana Sato",
    "Ivo Petrov",
    "Jana Novak",
    "Kofi Asante",
    "Leila Haddad",
    "Maximiliane von Hohenberg-Sternfeld",
    "Noor Rahman",
    "Oskar Lindqvist",
    "Paula Dias",
    "Quentin Moreau",
    "Rosa Delgado",
    "Sina Weber",
    "Teo Marin",
    "Uma Joshi",
    "Vera Kuznetsova",
    "Wanjiru Kamau",
    "Yusuf Demir",
];

fn many(role: GroupRole) -> impl Iterator<Item = GroupMember> {
    MANY.into_iter()
        .enumerate()
        .map(move |(i, name)| GroupMember {
            code: clarity_protocol::code::encode(&[i as u8 + 40; 32]),
            // Somebody has never shared a name.
            name: (i != 7).then(|| name.into()),
            role,
            blocked: false,
            online: i % 3 == 0,
            voice_channel_id: None,
        })
}

/// The groups of the demo, for scenes that open one.
pub(super) const CREW: &str = "crew";
const STUDIO: &str = "studio";
const LOUNGE: &str = "lounge";

fn text(id: &str, unread: u32, mentions: u32, mode: NotificationMode) -> GroupChannel {
    GroupChannel {
        id: id.into(),
        name: id.into(),
        kind: ChannelKind::Text,
        unread: Some(unread),
        mentions: Some(mentions),
        notification_mode: Some(mode),
        alert_revision: None,
        activity: None,
    }
}

fn voice(id: &str, name: &str) -> GroupChannel {
    GroupChannel {
        name: name.into(),
        kind: ChannelKind::Voice,
        unread: None,
        mentions: None,
        notification_mode: None,
        ..text(id, 0, 0, NotificationMode::All)
    }
}

fn group(id: &str, name: &str) -> GroupSnapshot {
    GroupSnapshot {
        id: id.into(),
        name: name.into(),
        direct: None,
        voice_enabled: Some(true),
        media: None,
        show_presence: true,
        show_voice: Some(false),
        channels: vec![],
        members: vec![],
        bans: vec![],
        ban_names: None,
        invites: vec![],
        gifs: None,
    }
}

fn direct(id: &str, person: Person, state: DirectState, unread: u32) -> GroupSnapshot {
    let open = matches!(state, DirectState::Active | DirectState::Archived);
    let messages = || text("messages", unread, 0, NotificationMode::All);
    GroupSnapshot {
        direct: Some(DirectConversation {
            peer: person.code(),
            name: Some(person.name().into()),
            ended_at: (state == DirectState::Archived).then(|| now() - 9 * DAY),
            state,
        }),
        voice_enabled: None,
        show_presence: false,
        show_voice: None,
        channels: open.then(messages).into_iter().collect(),
        ..group(id, "")
    }
}

pub(super) fn now() -> u64 {
    u64::try_from(crate::dates::now().unix_timestamp()).unwrap_or_default()
}

/// Two groups, one of them yours, and a direct message in every state.
pub(super) fn roster(me: &str) -> Vec<GroupSnapshot> {
    use NotificationMode::{All, Mentions, Muted};
    use Person::*;
    let you = |role| GroupMember {
        code: me.into(),
        name: None,
        role,
        blocked: false,
        online: true,
        voice_channel_id: None,
    };
    let in_lounge = |person: Person| GroupMember {
        voice_channel_id: Some(LOUNGE.into()),
        ..person.member(GroupRole::Member, true)
    };
    let crew = GroupSnapshot {
        channels: vec![
            text("general", 2, 0, All),
            text("trail-maps", 4, 1, All),
            text("photos", 12, 1, Muted),
            text("cabin-weekend-in-september-planning", 0, 0, Mentions),
            voice(LOUNGE, "Lounge"),
            voice("movies", "Movie night"),
        ],
        members: vec![
            you(GroupRole::Owner),
            GroupMember {
                role: GroupRole::Moderator,
                ..in_lounge(Mara)
            },
            in_lounge(Dan),
            in_lounge(Priya),
            Tomas.member(GroupRole::Member, false),
            Ren.member(GroupRole::Member, false),
        ],
        bans: vec![Jules.code()],
        ban_names: Some(vec![Jules.shared()]),
        invites: vec![GroupInvite {
            id: "waiting".into(),
            expires_at: now() + 25 * MINUTE,
        }],
        ..group(CREW, "Weekend crew")
    };
    let studio = GroupSnapshot {
        channels: vec![
            text("announcements", 5, 2, All),
            text("design-review", 0, 0, All),
            voice("standup", "Standup"),
        ],
        members: vec![
            Ade.member(GroupRole::Owner, true),
            Priya.member(GroupRole::Moderator, true),
            you(GroupRole::Member),
        ],
        ..group(STUDIO, "Studio North")
    };
    vec![
        crew,
        studio,
        direct("dm-ren", Ren, DirectState::Incoming, 0),
        direct("dm-tomas", Tomas, DirectState::Outgoing, 0),
        direct("dm-mara", Mara, DirectState::Active, 2),
        direct("dm-jules", Jules, DirectState::Archived, 0),
    ]
}

/// A group in which much goes on: twelve channels, and eight people in a call.
fn crowded(crew: &mut GroupSnapshot) {
    use NotificationMode::All;
    for (id, unread) in [
        ("gear", 0),
        ("recipes", 1),
        ("music", 0),
        ("lost-and-found", 0),
    ] {
        crew.channels.insert(4, text(id, unread, 0, All));
    }
    crew.channels.push(voice("quiet", "Quiet corner"));
    crew.channels.push(voice("games", "Board games"));
    for member in &mut crew.members[1..] {
        member.online = true;
        member.voice_channel_id = Some(LOUNGE.into());
    }
    let more = [Person::Noor, Person::Maximilian].map(|person| GroupMember {
        voice_channel_id: Some(LOUNGE.into()),
        ..person.member(GroupRole::Member, true)
    });
    crew.members.extend(more);
}

/// Every name as long as it can be, and more new messages than fit a badge.
fn long_names(crew: &mut GroupSnapshot) {
    crew.name = "Saturday Morning Mountain Rescue & Pancake Club".into();
    crew.channels[0].name = "cabin-weekend-in-september-planning-and-packing".into();
    crew.channels[1].mentions = Some(128);
    crew.channels[4].name = "Late night movies, snacks and terrible puns".into();
    crew.members[4] = GroupMember {
        voice_channel_id: Some(LOUNGE.into()),
        ..Person::Maximilian.member(GroupRole::Member, true)
    };
}

/// More of everything than fits, with names as long as the server takes them.
fn flood(me: &str) -> Vec<GroupSnapshot> {
    use NotificationMode::All;
    use Person::*;
    const CIRCLE: &str = "circle";
    const LONG: &str = "rules-questions-and-clarifications-for-everybody";
    let mut groups = roster(me);
    for (at, channel) in groups[1].channels.iter_mut().enumerate() {
        channel.unread = channel.unread.map(|_| 3 * at as u32 + 1);
    }
    let table = |person: Person| GroupMember {
        voice_channel_id: Some("table".into()),
        ..person.member(GroupRole::Member, true)
    };
    let circle = GroupSnapshot {
        channels: vec![
            text("lobby", 148, 0, All),
            text(LONG, 27, 3, All),
            text("snacks", 9, 0, All),
            text("next-date", 6, 0, All),
            text("pictures", 1, 0, All),
            voice("table", "The long table by the window"),
        ],
        members: vec![
            GroupMember {
                role: GroupRole::Owner,
                ..table(Tomas)
            },
            table(Ade),
            table(Ren),
            table(Jules),
            GroupMember {
                code: me.into(),
                name: None,
                ..Mara.member(GroupRole::Member, true)
            },
        ],
        ..group(CIRCLE, "The Thursday Evening Board Games and Pizza Circle")
    };
    groups.insert(2, circle);
    groups.push(direct("dm-priya", Priya, DirectState::Active, 11));
    groups.push(direct("dm-ade", Ade, DirectState::Incoming, 0));
    groups
}

/// Messages in the order they were sent.
#[derive(Default)]
pub(super) struct History(pub Vec<ChannelMessage>);

impl History {
    pub fn add(&mut self, author: &str, ago: u64, body: &str) -> &mut ChannelMessage {
        self.0.push(ChannelMessage {
            id: format!("message {}", self.0.len()),
            author: author.into(),
            body: body.into(),
            sent_at: now() - ago,
            attachment: None,
            media: None,
            reactions: Some(vec![]),
            emoji_reactions: Some(vec![]),
            reply: None,
            unread: Some(false),
            mentioned: Some(false),
            revision: Some(0),
        });
        self.0.last_mut().expect("just added")
    }
}

pub(super) fn file(kind: FileKind, name: &str, size: u32) -> Option<Attachment> {
    Some(Attachment::Available {
        kind,
        name: name.into(),
        size,
        expires_at: now() + 5 * DAY,
    })
}

pub(super) fn reacted(emoji: &[(&str, &[&str])]) -> Option<Vec<EmojiReaction>> {
    let all = emoji.iter().map(|(emoji, by)| EmojiReaction {
        emoji: (*emoji).into(),
        by: by.iter().map(|code| (*code).into()).collect(),
    });
    Some(all.collect())
}

fn general(me: &str) -> Vec<ChannelMessage> {
    use Person::*;
    let [mara, dan, priya] = [Mara, Dan, Priya].map(Person::code);
    let mut page = History::default();
    let two_days = 2 * DAY + 3 * HOUR;
    page.add(
        &mara,
        two_days,
        "Found a cabin by the lake that sleeps six.",
    )
    .attachment = file(FileKind::Png, "cabin-lake.png", 412_000);
    page.add(
        &dan,
        two_days - 4 * MINUTE,
        "That looks perfect. How far is the nearest trail?",
    );
    page.add(&mara, two_days - 6 * MINUTE, "About ten minutes on foot.");
    page.add(
        &mara,
        two_days - 7 * MINUTE,
        "There's a longer loop too, if the weather holds. It goes up behind the ridge and comes \
         back along the shore, so we would see the lake from both sides.",
    );
    let offer = "I can drive. Room for three plus bags.";
    page.add(&priya, DAY + HOUR, offer).emoji_reactions =
        reacted(&[("👍", &[&dan, me, &mara]), ("🎉", &[&mara])]);
    let answer = page.add(me, DAY + 50 * MINUTE, "Count me in. I'll bring the stove.");
    answer.revision = Some(1);
    answer.reply = Some(ReplyPreview::Visible {
        author: priya.clone(),
        excerpt: offer.into(),
    });
    page.add(&dan, 40 * MINUTE, "Packing list so far.")
        .attachment = file(FileKind::Text, "packing-list.txt", 2_300);
    page.add(me, 38 * MINUTE, "Looks good. I added a first aid kit.");
    page.add(&mara, 12 * MINUTE, "Who's bringing games?").unread = Some(true);
    let asks = page.add(
        &priya,
        9 * MINUTE,
        &format!("@{me} do you still have the tent?"),
    );
    asks.unread = Some(true);
    asks.mentioned = Some(true);
    page.0
}

/// Everything after the first message is new to you.
fn announcements(me: &str) -> Vec<ChannelMessage> {
    let [ade, priya] = [Person::Ade, Person::Priya].map(Person::code);
    let mut page = History::default();
    let first = "This is where we post what everybody should know.";
    page.add(&ade, 9 * DAY, first);
    for (author, ago, body) in [
        (&ade, 3 * DAY, "The studio is closed on Friday.".into()),
        (
            &priya,
            2 * DAY,
            "Design review moves to Thursday at ten.".into(),
        ),
        (
            &ade,
            DAY + 2 * HOUR,
            format!("@{me} can you bring the new covers?"),
        ),
        (
            &priya,
            DAY,
            "There is a room on the second floor for it.".into(),
        ),
        (
            &ade,
            2 * HOUR,
            format!("@{me} the printer works again, so you can use ours."),
        ),
    ] {
        let body: String = body;
        let message = page.add(author, ago, &body);
        message.unread = Some(true);
        message.mentioned = Some(body.starts_with('@'));
    }
    page.0
}

/// The first line was written `ago`, and the others soon after.
fn short(person: Person, me: &str, ago: u64, lines: &[(bool, &str)]) -> Vec<ChannelMessage> {
    let mut page = History::default();
    let code = person.code();
    for (i, (theirs, body)) in lines.iter().enumerate() {
        let author = if *theirs { &code } else { me };
        page.add(author, ago - i as u64 * 7 * MINUTE, body);
    }
    page.0
}

/// The whole key of a device in a demo or a test. It is made up.
pub(crate) fn device_key(n: usize) -> String {
    clarity_client::presence::group_creator_key([n as u8 + 11; 32])
}

/// The server lists these devices, with keys from 0 on. An empty name is none.
pub(crate) fn devices(names: &[&str], link: Option<DeviceLink>) -> GroupReply {
    let named = names
        .iter()
        .enumerate()
        .filter(|(_, name)| !name.is_empty());
    let named = named.map(|(n, name)| DeviceName {
        public_key: device_key(n),
        name: (*name).to_owned(),
    });
    GroupReply::Devices {
        names: Some(named.collect()),
        public_keys: (0..names.len()).map(device_key).collect(),
        link,
    }
}

/// The tokens of [`Groups::demo_scene`], to go through all of them. Those of
/// the app's own screens are in `AppState::apply_scene`, and those that begin
/// with `chat-` in `channel_demo.rs`.
#[cfg(test)]
pub(crate) const SCENES: &[&str] = &[
    "general",
    "studio",
    "members",
    "loading",
    "search",
    "draft",
    "unsent",
    "no-channels",
    "voice-only",
    "add-channel",
    "add-channel-taken",
    "crowd",
    "long-names",
    "add",
    "add-wrong",
    "invitation",
    "invitation-looking",
    "invitation-offline",
    "invitation-gone",
    "invitation-known",
    "invitation-refused",
    "invitation-full",
    "invitation-joining",
    "invitation-lost",
    "add-closed",
    "dm",
    "request",
    "request-running",
    "request-failed",
    "sent-request",
    "ended-dm",
    "record",
    "record-running",
    "record-look",
    "record-closed",
    "record-gone",
    "record-failed",
    "call",
    "call-watching",
    "call-deafened",
    "call-talking",
    "call-sharing",
    "call-picker",
    "call-joining",
    "call-reconnecting",
    "call-away",
    "call-ended",
    "settings-overview",
    "settings-channels",
    "settings-members",
    "settings-invitations",
    "settings-banned",
    "settings-danger",
    "settings-overview-member",
    "settings-overview-typing",
    "settings-channels-many",
    "settings-channels-typing",
    "settings-channels-taken",
    "settings-channels-busy",
    "settings-channels-no-calls",
    "settings-members-many",
    "settings-members-moderator",
    "settings-invitations-many",
    "settings-invitations-none",
    "settings-invitations-full",
    "settings-invitations-old-server",
    "settings-banned-many",
    "settings-banned-none",
    "settings-danger-member",
    "revoke",
    "ask",
    "running",
    "failed",
    "lost-access",
    "connecting",
    "offline",
    "not-enabled",
    "refused",
    "empty",
    "read",
    "flood",
    "privacy",
    "privacy-none",
    "privacy-offline",
    "linked-devices",
    "devices-none",
    "devices-new",
    "devices-full",
    "devices-old-server",
    "devices-remove",
    "devices-linked",
    "devices-recovered",
    "devices-leave",
    "devices-removed",
    "devices-wrong-code",
    "devices-sheet",
    "devices-sheet-asking",
    "devices-sheet-failed",
    "devices-sheet-over",
    "devices-sheet-used",
    "device-code",
    "device-code-running",
    "device-code-lost",
    "device-code-over",
    "device-code-own",
    "device-code-linked",
    "device-code-recovered",
    "recovery-linked",
    "recovery-code",
    "recovery-wrong",
    "call-failed",
    "alerts-trouble",
    "call-quiet",
    "call-alone",
    "call-pair",
    "call-crowd",
    "call-long-names",
    "call-two-screens",
    "call-crowd-watching",
    "call-waiting",
    "call-screen-paused",
    "call-reduced",
    "call-full",
    "call-own-window",
    "push-to-talk.call",
    "push-to-talk-refused.call",
    "call-interrupted",
    "call-returned",
    "call-no-audio",
    "call-no-speakers",
    "call-share-starting",
    "call-share-paused",
    "call-share-changing",
    "call-share-failed",
    "call-share-gone",
    "call-share-lost",
    "call-share-kept",
    "call-watching.call-sharing",
    "call-picker-chosen",
    "call-picker-change",
    "call-picker-empty",
    "call-picker-opening",
    "call-picker-missing",
    "call-picker-blocked",
    "call-watching.call-share-paused",
    "call-watching.call-chat",
    "call-members",
];

impl Groups {
    /// Signs in to no server at all and fills in what it would have said.
    pub fn seed_demo(&mut self, ctx: &egui::Context, store: &Store) {
        self.connect_demo(store);
        self.setup.found_demo(&["Desk speakers", "Headset"]);
        let me = self.me.to_string();
        self.answer(Ok(GroupReply::Snapshot {
            groups: roster(&me),
        }));
        let to_mara = [
            (true, "Did you get the lake photos?"),
            (false, "Yes, they turned out great."),
            (true, "I'll bring prints on Saturday."),
        ];
        self.open_direct("dm-jules");
        let last = [(true, "Thanks for everything. See you around.")];
        let before_the_end = 9 * DAY + HOUR;
        self.chats
            .answer(short(Person::Jules, &me, before_the_end, &last));
        self.open_direct("dm-mara");
        self.chats.answer(short(Person::Mara, &me, HOUR, &to_mara));
        self.open_channel(STUDIO, "announcements");
        self.chats.answer(announcements(&me));
        self.open_channel(CREW, "trail-maps");
        let maps = [
            (true, "The ridge path is closed until Friday."),
            (true, "Here is the other one, with the bridge marked."),
        ];
        self.chats.answer(short(Person::Dan, &me, HOUR, &maps));
        self.open_channel(CREW, "general");
        self.chats.answer(general(&me));
        let (width, height) = (640, 400);
        let size = [width as usize, height as usize];
        let image = egui::ColorImage::from_rgba_unmultiplied(size, &picture(width, height));
        self.demo_preview(ctx.load_texture("demo picture", image, Default::default()));
    }

    /// The demo fills this, not a server.
    pub fn in_demo(&self) -> bool {
        matches!(
            self.link,
            Link::Up {
                socket: Socket::Demo(_),
                ..
            }
        )
    }

    /// Shows what one token of `CLARITY_SCENE` names. False when it is not
    /// one of these. `SCENES` above lists them all.
    pub fn demo_scene(&mut self, ctx: &egui::Context, store: &Store, token: &str) -> bool {
        match token {
            "general" => {}
            scene if scene.starts_with("record") => return self.demo_recording(ctx, scene),
            "studio" => self.open_group(STUDIO),
            "members" => self.panels.members = Some(true),
            // Nothing has been read from this one yet.
            "loading" => self.open_channel(STUDIO, "design-review"),
            "search" => {
                // Or the message box would take the cursor for somebody who just came.
                self.in_view = true;
                self.chats.demo_search("cabin");
            }
            "draft" => self.chats.demo_draft("I'll bring the big tent, and"),
            "unsent" => self.chats.demo_unsent("The tent fits four."),
            "no-channels" => self.change_demo(|crew| crew.channels.clear()),
            "voice-only" => self.change_demo(|crew| {
                crew.channels.retain(|c| c.kind == ChannelKind::Voice);
            }),
            "add-channel" => self.add_channel(CREW, false),
            "add-channel-taken" => {
                self.add_channel(CREW, false);
                self.new_channel.demo_name("photos");
                self.issue(GroupCommand::CreateChannel {
                    group_id: CREW.into(),
                    name: "photos".into(),
                    kind: ChannelKind::Text,
                });
                self.deliver();
                self.answer(Err(GroupError::Conflict));
            }
            "crowd" => {
                self.change_demo(crowded);
                self.demo_call(ctx, "away");
                let everyone = self.roster()[0].members[1..]
                    .iter()
                    .map(|member| VoicePeer {
                        sid: member.code.clone(),
                        code: member.code.clone(),
                        microphone: RemoteMic::Silent,
                        screen: RemoteScreen::None,
                    })
                    .collect();
                self.voice.says(ctx, vec![VoiceEvent::Roster(everyone)]);
            }
            "long-names" => {
                self.change_demo(long_names);
                let mut groups = self.roster().to_vec();
                groups.push(direct(
                    "dm-maximilian",
                    Person::Maximilian,
                    DirectState::Incoming,
                    0,
                ));
                self.confirm(groups, None, Instant::now());
            }
            "add" => self.open_add(),
            "add-wrong" => {
                self.open_add();
                self.private.show(Page::Add);
                if let Content::Add { link, wrong } = &mut self.private.content {
                    *link = "https://clarity.example/join#0b6e7469".into();
                    *wrong = true;
                }
            }
            "invitation" => self.demo_invitation("open"),
            // Whoever runs the server lets somebody else create groups.
            "add-closed" => {
                self.open_add();
                self.may_create = false;
            }
            "dm" => self.open_direct("dm-mara"),
            "request" => self.open_direct("dm-ren"),
            "request-running" | "request-failed" => {
                let id = "dm-ren".to_owned();
                self.open_direct(&id);
                self.issue(GroupCommand::AcceptDirect { id });
                self.deliver();
                if token == "request-failed" {
                    self.answer(Err(GroupError::Unavailable));
                }
            }
            "sent-request" => self.open_direct("dm-tomas"),
            "ended-dm" => self.open_direct("dm-jules"),
            "ask" => self.ask_first(GroupCommand::Leave {
                group_id: STUDIO.into(),
            }),
            "revoke" => {
                self.open_demo_settings(Section::Invitations, "");
                self.ask_first(GroupCommand::RevokeInvite {
                    group_id: CREW.into(),
                    invite_id: "waiting".into(),
                });
            }
            "running" | "failed" => {
                self.open_demo_settings(Section::Overview, "");
                self.issue(GroupCommand::SetPresence {
                    group_id: CREW.into(),
                    visible: false,
                    include_voice: None,
                });
                self.deliver();
                if token == "failed" {
                    self.answer(Err(GroupError::Unavailable));
                }
            }
            "lost-access" => {
                self.open_channel(CREW, "photos");
                self.change_demo(|crew| crew.channels.retain(|c| c.id != "photos"));
            }
            "connecting" => {
                self.use_account(None);
                self.link.connect(Socket::Demo(vec![]));
            }
            "offline" => {
                let now = Instant::now();
                self.follow_connection(now);
                self.link = lost(Trouble::Unreachable);
                self.chats.demo_link(lost(Trouble::Unreachable));
                self.a_moment_passes(now);
            }
            "not-enabled" => {
                self.use_account(None);
                self.link = lost(Trouble::NotEnabled);
                self.open_add();
            }
            "refused" => self.refused(),
            "alerts-trouble" => self.alerts = alerts::Monitor::Backoff(Instant::now()),
            "empty" => {
                self.use_account(None);
                self.connect_demo(store);
                self.answer(Ok(GroupReply::Snapshot { groups: vec![] }));
            }
            "read" => {
                let mut groups = self.roster().to_vec();
                groups.retain(|group| match &group.direct {
                    Some(direct) => direct.state != DirectState::Incoming,
                    None => true,
                });
                for group in &mut groups {
                    for channel in &mut group.channels {
                        channel.unread = channel.unread.map(|_| 0);
                        channel.mentions = channel.mentions.map(|_| 0);
                    }
                    for member in &mut group.members {
                        member.voice_channel_id = None;
                    }
                }
                self.confirm(groups, None, Instant::now());
            }
            "flood" => {
                let groups = flood(&self.me);
                self.confirm(groups, None, Instant::now());
            }
            "privacy" => self.demo_account(
                AccountSection::Blocks,
                GroupCommand::ListBlocks,
                Ok(GroupReply::Blocks {
                    codes: vec![Person::Jules.code(), Person::Ade.code()],
                    names: Some(vec![Person::Jules.shared()]),
                }),
            ),
            "privacy-none" => self.demo_account(
                AccountSection::Blocks,
                GroupCommand::ListBlocks,
                Ok(GroupReply::Blocks {
                    codes: vec![],
                    names: None,
                }),
            ),
            "privacy-offline" => {
                self.use_account(None);
                self.link = lost(Trouble::Unreachable);
            }
            "linked-devices" => self.demo_devices(Ok(&["Pixel 9, Chrome", ""])),
            "devices-none" => self.demo_devices(Ok(&[])),
            "devices-new" => {
                self.use_account(None);
                self.connect_demo(store);
                self.answer(Ok(GroupReply::Snapshot { groups: vec![] }));
            }
            "devices-full" => self.demo_devices(Ok(&[
                "Pixel 9, Chrome",
                "iPad, Safari",
                "Windows computer",
                "Studio Mac, Safari",
                "Living room",
                "Linux, Firefox",
                "Chromebook, Chrome",
                "",
            ])),
            "devices-old-server" => {
                self.demo_devices(Ok(&["", ""]));
                self.links = false;
            }
            "devices-remove" => {
                self.demo_devices(Ok(&["Pixel 9, Chrome", ""]));
                self.ask_first(GroupCommand::RevokeDevice {
                    public_key: device_key(0),
                });
            }
            "devices-linked" => {
                self.demo_linked(store);
                self.demo_devices(Err(GroupError::Forbidden));
            }
            "devices-recovered" | "devices-leave" => {
                self.demo_linked(store);
                self.demo_devices(Ok(&["Pixel 9, Chrome"]));
                if let Content::Devices { leaving, .. } = &mut self.private.content {
                    *leaving = token == "devices-leave";
                }
            }
            "devices-removed" => {
                self.demo_linked(store);
                self.refused();
            }
            "devices-wrong-code" => {
                self.demo_devices(Ok(&[]));
                if let Content::Devices { entry, .. } = &mut self.private.content {
                    *entry = "K7QM4".into();
                }
                self.linking.enter(Err(Problem::NoCode));
            }
            "recovery-code" => self.demo_account(
                AccountSection::Recovery,
                GroupCommand::IssueRecovery,
                Ok(GroupReply::RecoveryIssued {
                    // As long as a real one.
                    token: "example0".repeat(8),
                }),
            ),
            "recovery-wrong" => {
                let token = "example9".repeat(8);
                self.private.show(Page::Account(AccountSection::Recovery));
                if let Content::Recovery { entry, .. } = &mut self.private.content {
                    entry.clone_from(&token);
                }
                self.demo_account(
                    AccountSection::Recovery,
                    GroupCommand::Recover { token },
                    Err(GroupError::Forbidden),
                );
            }
            "recovery-linked" => {
                self.demo_linked(store);
                self.demo_account(
                    AccountSection::Recovery,
                    GroupCommand::ListDevices,
                    Err(GroupError::Forbidden),
                );
            }
            token => {
                if let Some(state) = token.strip_prefix("invitation-") {
                    self.demo_invitation(state);
                    return true;
                }
                if let Some(state) = token.strip_prefix("devices-sheet") {
                    self.demo_link_sheet(state.trim_start_matches('-'));
                    return true;
                }
                if let Some(state) = token.strip_prefix("device-code") {
                    self.demo_device_code(store, state.trim_start_matches('-'));
                    return true;
                }
                if let Some(chat) = token.strip_prefix("chat-") {
                    return self.demo_chat(ctx, chat);
                }
                if let Some(call) = token.strip_prefix("call") {
                    return self.demo_call(ctx, call.trim_start_matches('-'));
                }
                let Some(token) = token.strip_prefix("settings-") else {
                    return false;
                };
                let (name, variant) = token.split_once('-').unwrap_or((token, ""));
                return section(name).is_some_and(|s| self.open_demo_settings(s, variant));
            }
        }
        true
    }

    /// An invitation that Mara sent, after the server and the user did what
    /// this state says.
    fn demo_invitation(&mut self, state: &str) {
        self.open_invitation("0b6e746969f748158a8602d8347f951b".into());
        let known = state == "known";
        let offer = InvitationPreview {
            id: if known { CREW } else { "film-club" }.into(),
            group: if known { "Weekend crew" } else { "Film club" }.into(),
            members: 5,
            full: state == "full",
            from: Some(Person::Mara.name().into()),
        };
        self.answer_invitation(match state {
            "looking" => return,
            "offline" => Previewed::Offline,
            "gone" => Previewed::Gone,
            _ => Previewed::Offered(offer),
        });
        let refused = match state {
            "joining" => None,
            "refused" => Some(GroupError::Forbidden),
            "lost" => Some(GroupError::Unavailable),
            _ => return,
        };
        self.join();
        self.deliver();
        if let Some(error) = refused {
            self.answer(Err(error));
        }
    }

    /// One section of the first group's settings, in a state it can be in.
    fn open_demo_settings(&mut self, section: Section, variant: &str) -> bool {
        let channel = |id: &str| Field::Channel(id.into());
        match (section, variant) {
            (Section::Invitations, "none" | "full" | "many" | "old-server") | (_, "") => {}
            (Section::Overview | Section::Danger, "member") => {
                self.open_group_settings(STUDIO, section);
                return true;
            }
            (Section::Overview, "typing") => {
                self.type_demo(Field::Group, "Weekend crew and everybody they bring");
            }
            (Section::Channels, "many") => self.change_demo(|crew| {
                for name in ["recipes", "climbing", "music", "book-club", "for-sale"] {
                    crew.channels.push(text(name, 0, 0, NotificationMode::All));
                }
                for name in ["Kitchen", "Quiet room", "Games", "Late night talks"] {
                    crew.channels.push(voice(name, name));
                }
            }),
            (Section::Channels, "typing") => self.type_demo(channel("photos"), "photos"),
            (Section::Channels, "taken") => {
                self.type_demo(channel("photos"), "General");
                self.issue(GroupCommand::RenameChannel {
                    group_id: CREW.into(),
                    channel_id: "photos".into(),
                    name: "General".into(),
                });
                self.deliver();
                self.answer(Err(GroupError::Conflict));
            }
            (Section::Channels, "busy") => {
                self.type_demo(Field::NewChannel { voice: false }, "recipes");
                self.issue(GroupCommand::CreateChannel {
                    group_id: CREW.into(),
                    name: "recipes".into(),
                    kind: ChannelKind::Text,
                });
                self.deliver();
            }
            (Section::Channels, "no-calls") => {
                self.change_demo(|crew| crew.voice_enabled = Some(false));
            }
            (Section::Members, "many") => {
                self.change_demo(|crew| crew.members.extend(many(GroupRole::Member)));
            }
            (Section::Members, "moderator") => self.change_demo(|crew| {
                for member in &mut crew.members {
                    member.role = match member.role {
                        GroupRole::Owner => GroupRole::Moderator,
                        GroupRole::Moderator => GroupRole::Owner,
                        GroupRole::Member => GroupRole::Member,
                    };
                }
            }),
            (Section::Banned, "many") => self.change_demo(|crew| {
                let (codes, names): (Vec<_>, Vec<_>) = many(GroupRole::Member)
                    .take(19)
                    .map(|m| (m.code.clone(), m.name.map(|name| (m.code, name))))
                    .unzip();
                crew.bans.extend(codes);
                let names = names.into_iter().flatten();
                let names = names.map(|(code, name)| SharedName { code, name });
                crew.ban_names.get_or_insert_default().extend(names);
            }),
            (Section::Banned, "none") => self.change_demo(|crew| crew.bans.clear()),
            _ => return false,
        }
        if section == Section::Invitations {
            return self.open_demo_invitations(variant);
        }
        self.open_demo_section(section);
        true
    }

    fn open_demo_section(&mut self, section: Section) {
        // Opening a page forgets what failed on the last one.
        let failed = self.requests.retry();
        self.open_group_settings(CREW, section);
        if let Some(command) = failed {
            self.issue(command);
            self.deliver();
            self.answer(Err(GroupError::Conflict));
        }
    }

    /// A name that is being typed in the settings of the first group.
    fn type_demo(&mut self, field: Field, name: &str) {
        self.forms.focus = Focus::Into(field.clone());
        self.forms.names.insert((CREW.into(), field), name.into());
    }

    fn open_demo_invitations(&mut self, variant: &str) -> bool {
        let invite = |id: &str, left| GroupInvite {
            id: id.into(),
            expires_at: now() + left,
        };
        match variant {
            "none" => {
                self.change_demo(|crew| crew.invites.clear());
                self.open_group_settings(CREW, Section::Invitations);
                return true;
            }
            "full" => {
                self.invite(CREW);
                self.deliver();
                self.answer(Err(GroupError::LimitReached));
                return true;
            }
            "many" => self.change_demo(|crew| {
                let left = [2, 5, 20, 26, 50, 121].map(|hours| hours * HOUR);
                let more = left.map(|left| invite(&left.to_string(), left));
                crew.invites.extend(more);
            }),
            _ => {}
        }
        self.invite(CREW);
        self.deliver();
        let mut groups = self.roster().to_vec();
        groups[0].invites.push(invite("fresh", DAY));
        self.answer(Ok(GroupReply::InviteCreated {
            groups,
            invite_id: "fresh".into(),
            token: "0b6e746969f748158a8602d8347f951b".into(),
        }));
        self.links = variant != "old-server";
        true
    }

    /// The first group, changed and pushed by the server.
    pub(super) fn change_demo(&mut self, change: impl FnOnce(&mut GroupSnapshot)) {
        let mut groups = self.roster().to_vec();
        change(&mut groups[0]);
        self.confirm(groups, None, Instant::now());
    }

    fn demo_account(&mut self, section: AccountSection, ask: GroupCommand, reply: Reply) {
        self.private.show(Page::Account(section));
        self.issue(ask);
        self.deliver();
        self.answer(reply);
    }

    /// The page of linked devices with these. An empty name is none.
    fn demo_devices(&mut self, names: Result<&[&str], GroupError>) {
        let reply = names.map(|names| devices(names, None));
        self.demo_account(AccountSection::Devices, GroupCommand::ListDevices, reply);
    }

    /// The sheet with a code for one more device.
    fn demo_link_sheet(&mut self, state: &str) {
        self.demo_devices(Ok(&[""]));
        self.private.link_sheet().expect("on its page").open();
        self.ask_for_missing();
        self.deliver();
        if state == "asking" {
            return;
        }
        self.answer(match state {
            "failed" => Err(GroupError::RateLimited),
            _ => Ok(GroupReply::DeviceLinkIssued {
                id: "code".into(),
                code: "K7QM4RTX9P".into(),
                seconds: 600,
            }),
        });
        let link = |used_by| DeviceLink {
            id: "code".into(),
            used_by,
        };
        let found = match state {
            "over" => devices(&[""], None),
            "used" => devices(&["", "Pixel 9, Chrome"], Some(link(Some(device_key(1))))),
            _ => return self.ask_for_missing(),
        };
        self.issue(GroupCommand::ListDevices);
        self.deliver();
        self.answer(Ok(found));
    }

    /// The sheet that asks about the link of another device.
    fn demo_device_code(&mut self, store: &Store, state: &str) {
        if matches!(state, "linked" | "recovered") {
            self.demo_linked(store);
            self.account = self.account.looked_after(state == "recovered");
        }
        self.offer_device_code("K7QM4RTX9P".into());
        let found = match state {
            "running" => return self.linking.accept(),
            "lost" => Redeemed::Lost,
            "over" => Redeemed::Refused(GroupError::InvalidInvite),
            "own" => Redeemed::Refused(GroupError::Invalid),
            _ => return,
        };
        self.answer_device_code(found);
    }

    /// This device uses the groups of another one.
    fn demo_linked(&mut self, store: &Store) {
        self.use_account(Some([9; 32]));
        self.connect_demo(store);
        let me = self.me.to_string();
        self.answer(Ok(GroupReply::Snapshot {
            groups: roster(&me),
        }));
    }

    /// Puts people into the lounge with the user, or lets something happen in
    /// the call that is there. `call-crowd.call-sharing` does both.
    fn demo_call(&mut self, ctx: &egui::Context, scene: &str) -> bool {
        let people = callers(scene);
        if people.is_some() || self.call().is_none() {
            let people = people.or_else(|| callers("")).unwrap_or_default();
            self.start_demo_call(ctx, scene, people);
        }
        if !self.demo_event(ctx, scene) {
            return false;
        }
        if scene != "away" {
            self.open_call();
        }
        true
    }

    fn start_demo_call(&mut self, ctx: &egui::Context, scene: &str, people: Vec<VoicePeer>) {
        use Person::*;
        let join = |person: Person| person.member(GroupRole::Member, true);
        match scene {
            "crowd" | "crowd-watching" => self.change_demo(|crew| {
                crew.members.extend([Jules, Ade, Sofia, Ben].map(join));
            }),
            // As long as the server lets them be. Nobody here is a contact, or
            // your own name for them would show.
            "long-names" => self.change_demo(|crew| {
                crew.name = "Weekend crew and everybody who came last year".into();
                let lounge = crew.channels.iter_mut().find(|c| c.id == LOUNGE);
                lounge.expect("a lounge").name = "planning-the-cabin-weekend-in-september".into();
                let names = [
                    (Sofia, "Wilhelmina Featherstonehaugh-Montgomery"),
                    (Ben, "Maximiliano de la Fuente y Rodríguez III"),
                    (Jules, "Donaudampfschifffahrtsgesellschaftskapit"),
                ];
                crew.members.extend(names.map(|(person, name)| GroupMember {
                    name: Some(name.into()),
                    ..join(person)
                }));
            }),
            _ => {}
        }
        let speaks = people
            .first()
            .filter(|peer| peer.microphone == RemoteMic::Open)
            .map(|peer| VoiceEvent::Speech {
                peer: peer.clone(),
                at: long(),
            });
        self.voice.join((CREW, LOUNGE), |_| {
            Port::demo_with(self.voice_line.volumes.clone())
        });
        self.called = Some((CREW.into(), LOUNGE.into()));
        if scene != "joining" {
            let connected = [VoiceEvent::Connected, VoiceEvent::Roster(people)];
            self.voice
                .says(ctx, connected.into_iter().chain(speaks).collect());
        }
    }

    /// What happens in the call of a scene. False when there is no such scene.
    fn demo_event(&mut self, ctx: &egui::Context, scene: &str) -> bool {
        use VoiceEvent as E;
        const AV1: VideoCodecId = VideoCodecId::Av1;
        let dan = || format!("{:?}", Person::Dan);
        let talk = [E::Publishing];
        match scene {
            "deafened" => {
                self.voice.act(CallAct::Deafen);
                self.voice.says(ctx, vec![E::Deafened]);
            }
            "talking" | "interrupted" | "returned" => {
                self.voice.act(CallAct::Unmute);
                let then = match scene {
                    "talking" => vec![E::OwnSpeech { at: long() }],
                    "interrupted" => vec![E::Recovering],
                    _ => vec![E::Recovering, E::Connected],
                };
                self.voice.says(ctx, talk.into_iter().chain(then).collect());
            }
            "failed" => {
                self.voice.act(CallAct::Unmute);
                self.voice.says(ctx, vec![E::InputFailed]);
            }
            "no-speakers" => self.voice.says(ctx, vec![E::SpeakersGone]),
            "reconnecting" => self.voice.says(ctx, vec![E::Recovering]),
            "ended" => self.voice.says(ctx, vec![E::Ended(VoiceEnd::Lost)]),
            "no-audio" => self.voice.says(ctx, vec![E::AudioUnavailable]),
            "full" => {
                self.voice.act(CallAct::FullScreen(dan()));
            }
            "own-window" => {
                self.voice.act(CallAct::PopOut(dan()));
            }
            "chat" => self.panels.call = Some(CallSide::Chat),
            "members" => self.panels.call = Some(CallSide::Members),
            "sharing" => self.voice.pose_share(shared()),
            "share-lost" => {
                self.voice.pose_share(shared());
                self.voice.says(ctx, vec![E::Recovering, E::Connected]);
            }
            scene if scene.starts_with("share-") => {
                let then = match scene {
                    "share-paused" => E::Sharing(ShareStatus::Paused(AV1)),
                    "share-gone" => E::ShareNotice(ShareNotice::SourceGone),
                    "share-failed" => E::Sharing(ShareStatus::Failed),
                    "share-starting" => E::Sharing(ShareStatus::Starting),
                    "share-changing" => E::Sharing(ShareStatus::Changing(AV1)),
                    "share-kept" => E::ShareNotice(ShareNotice::NotChanged),
                    _ => return false,
                };
                if scene != "share-starting" && scene != "share-failed" {
                    self.voice.pose_share(shared());
                }
                if matches!(scene, "share-starting" | "share-changing" | "share-kept") {
                    let next = frame((1280, 800), document);
                    self.voice.pose_share(Posed::Picking(vec![]));
                    self.voice
                        .pose_share(Posed::Opening(DEMO_WINDOW, Some(next)));
                    // What has opened goes to the worker, which then answers.
                    self.voice.says(ctx, vec![]);
                }
                if scene == "share-kept" {
                    let changing = E::Sharing(ShareStatus::Changing(AV1));
                    self.voice.says(ctx, vec![changing]);
                }
                self.voice.says(ctx, vec![then]);
            }
            scene if scene.starts_with("picker") => {
                const CAPTURE: (SharingPart, &str) =
                    (SharingPart::Capture, "d3d11screencapturesrc");
                if scene == "picker-change" {
                    self.voice.pose_share(shared());
                }
                self.voice.pose_share(match scene {
                    "picker-empty" => Posed::Empty,
                    "picker-missing" => Posed::Missing(SharingGap::Missing(CAPTURE.0, CAPTURE.1)),
                    "picker-blocked" => Posed::Missing(SharingGap::Blocked(CAPTURE.0, CAPTURE.1)),
                    _ => Posed::Picking(sources()),
                });
                match scene {
                    "picker" | "picker-empty" | "picker-missing" | "picker-blocked" => {}
                    "picker-chosen" | "picker-change" => {
                        self.voice.pose_share(Posed::Chosen(DEMO_WINDOW));
                    }
                    "picker-opening" => {
                        self.voice.pose_share(Posed::Opening(DEMO_DISPLAY, None));
                    }
                    _ => return false,
                }
            }
            scene => return callers(scene).is_some(),
        }
        true
    }
}

/// The screen that the user shares in some scenes.
pub(super) fn shared() -> Posed {
    Posed::Live("Display 1", "Music", frame((640, 360), picture))
}

/// Who is in the lounge with the user, and what they share. None when a scene
/// is about something else.
fn callers(scene: &str) -> Option<Vec<VoicePeer>> {
    use Person::*;
    use RemoteMic::{Open, Silent};
    use RemoteScreen as R;
    const WIDE: (u32, u32) = (1280, 720);
    let peer = |person: Person, microphone, screen| VoicePeer {
        sid: format!("{person:?}"),
        code: person.code(),
        microphone,
        screen,
    };
    let shared = |paused| R::Available {
        sid: "screen".into(),
        paused,
        audio: Some("sound".into()),
    };
    // One speaks, one may share something, and one is muted.
    let three = |mara, dan| {
        vec![
            peer(Mara, Open, mara),
            peer(Dan, Open, dan),
            peer(Priya, Silent, R::None),
        ]
    };
    let hills = || watched(WIDE, picture);
    let page = || watched((960, 1000), document);
    let more = |ade| {
        vec![
            peer(Tomas, Open, R::None),
            peer(Ren, Silent, R::None),
            peer(Jules, Open, R::None),
            peer(Ade, Open, ade),
            peer(Sofia, Silent, R::None),
            peer(Ben, Silent, R::None),
        ]
    };
    Some(match scene {
        "" | "joining" | "away" => three(R::None, shared(false)),
        "long-names" => vec![
            peer(Sofia, Open, R::None),
            peer(Ben, Silent, shared(false)),
            peer(Jules, Silent, R::None),
        ],
        "quiet" => three(R::None, R::None),
        "alone" => vec![],
        "pair" => vec![peer(Mara, Open, R::None)],
        "crowd" => [three(R::None, shared(false)), more(R::None)].concat(),
        "crowd-watching" => [three(page(), hills()), more(shared(false))].concat(),
        "watching" | "full" | "own-window" => three(R::None, hills()),
        "two-screens" => three(page(), hills()),
        "waiting" | "screen-paused" | "reduced" => {
            let mut screen = hills();
            let R::Watching {
                paused,
                frames,
                quality,
                ..
            } = &mut screen
            else {
                return None;
            };
            match scene {
                "waiting" => *frames = FrameSink::default(),
                "screen-paused" => *paused = true,
                _ => {
                    *quality = ScreenQuality::Limited {
                        speech: true,
                        healthy: 0,
                    }
                }
            }
            three(R::None, screen)
        }
        _ => return None,
    })
}

/// A screen that has just sent a picture.
fn watched((width, height): (u32, u32), draw: fn(u32, u32) -> Vec<u8>) -> RemoteScreen {
    let frames = FrameSink::default();
    frames.put(frame((width, height), draw));
    RemoteScreen::Watching {
        startup: Default::default(),
        sid: "screen".into(),
        paused: false,
        audio: Some("sound".into()),
        frames,
        volume: 80,
        quality: Default::default(),
        stats: Some(ScreenStats {
            width,
            height,
            decoded_frames: 60,
            fps: 30,
            kbps: 2_400,
            ..Default::default()
        }),
    }
}

fn section(token: &str) -> Option<Section> {
    Some(match token {
        "overview" => Section::Overview,
        "channels" => Section::Channels,
        "members" => Section::Members,
        "invitations" => Section::Invitations,
        "banned" => Section::Banned,
        "danger" => Section::Danger,
        _ => return None,
    })
}

fn connected() -> Link<Socket> {
    let mut link = Link::default();
    link.connect(Socket::Demo(vec![]));
    link
}

/// Not tried again while anybody looks at it.
fn lost(why: Trouble) -> Link<Socket> {
    let mut link = connected();
    link.closed(why, Instant::now() + Duration::from_secs(HOUR));
    link
}

/// A server that answers only when told to.
impl Groups {
    fn connect_demo(&mut self, store: &Store) {
        self.bind(store);
        self.link.connect(Socket::Demo(vec![]));
        self.chats.demo_link(connected());
        self.deliver();
    }

    /// Sends the next command, as a frame would.
    pub(crate) fn deliver(&mut self) {
        self.submit(Instant::now());
    }

    /// A lost connection counts only after it.
    fn a_moment_passes(&mut self, now: Instant) {
        self.follow_connection(now);
        self.follow_connection(now + Live::MOMENT);
    }

    /// The server says where the invitation leads that is open.
    pub(crate) fn answer_invitation(&mut self, found: Previewed) {
        let invitation = self.invitation.as_mut();
        invitation.expect("one is open").found(found);
    }

    /// The code of another device goes out, and the server says this.
    pub(crate) fn answer_device_code(&mut self, found: Redeemed) {
        self.linking.accept();
        let (_, answer) = self.linking.ask().expect("a code to send");
        // The next frame reads it.
        let _ = answer.send(found);
    }

    /// The server answers the command that went out last.
    pub(crate) fn answer(&mut self, reply: Reply) {
        self.reply(reply);
        self.receive(Instant::now());
    }

    /// The same, but the app only sees it with its next frame.
    pub(crate) fn reply(&mut self, reply: Reply) {
        let Some(Socket::Demo(log)) = self.link.socket() else {
            panic!("the demo is not connected")
        };
        let (_, tx) = log.pop().expect("a command to answer");
        // Nobody waits any more when the page behind it is gone.
        let _ = tx.send(reply);
    }
}

#[cfg(test)]
impl Groups {
    /// Signed in with this roster.
    pub(crate) fn connected(store: &Store, groups: Vec<GroupSnapshot>) -> Self {
        let mut signed_in = Self::default();
        signed_in.connect_demo(store);
        signed_in.answer(Ok(GroupReply::Snapshot { groups }));
        signed_in
    }

    /// A change somebody else made.
    pub(crate) fn push_roster(&mut self, groups: Vec<GroupSnapshot>) {
        self.confirm(groups, None, Instant::now());
    }

    /// The commands that went out and have no answer yet.
    pub(crate) fn sent(&mut self) -> Vec<GroupCommand> {
        match self.link.socket() {
            Some(Socket::Demo(log)) => log.iter().map(|(command, _)| command.clone()).collect(),
            _ => vec![],
        }
    }

    pub(crate) fn busy(&self) -> bool {
        self.requests.running()
    }

    /// The server can't be reached any more, and a moment passes. What it said
    /// before that is still read.
    pub(crate) fn lose_connection(&mut self, now: Instant) {
        self.end_connection(Trouble::Unreachable, now);
        self.a_moment_passes(now);
    }

    pub(super) fn end_connection(&mut self, why: Trouble, now: Instant) {
        self.follow_connection(now);
        if let Some(socket) = self.link.socket() {
            *socket = Socket::Closed(why);
        }
        self.receive(now);
    }

    /// It can be reached again.
    pub(crate) fn reconnect(&mut self) {
        self.link.connect(Socket::Demo(vec![]));
    }

    /// When a lost connection is tried again.
    pub(crate) fn next_try(&self) -> Option<Instant> {
        self.link.wake()
    }

    /// Joins the call of the demo without going to it.
    pub(crate) fn call_demo(&mut self, ctx: &egui::Context) {
        assert!(self.demo_call(ctx, "away"));
    }

    /// What the worker of the call reports.
    pub(crate) fn call_says(&mut self, ctx: &egui::Context, events: Vec<VoiceEvent>) {
        self.voice.queue(events);
        self.drive_call(ctx, false);
    }

    /// Dan pauses the shared screen, or goes on.
    pub(crate) fn call_pauses(&mut self, ctx: &egui::Context, paused: bool) {
        let screen = RemoteScreen::Available {
            sid: "screen".into(),
            paused,
            audio: None,
        };
        let dan = VoicePeer {
            sid: "Dan".into(),
            code: Person::Dan.code(),
            microphone: RemoteMic::Open,
            screen,
        };
        self.call_says(ctx, vec![VoiceEvent::Roster(vec![dan])]);
    }

    /// Everybody in the call does what they do in this scene of it.
    pub(crate) fn call_people(&mut self, ctx: &egui::Context, scene: &str) {
        let people = callers(scene).expect("a scene of the call");
        self.call_says(ctx, vec![VoiceEvent::Roster(people)]);
    }

    /// The microphone is open for a voice message.
    #[cfg(test)]
    pub(crate) fn records_voice(&self) -> bool {
        self.chats.hear()
    }

    /// What the worker of the call was told to use.
    #[cfg(test)]
    pub(crate) fn call_devices(&self) -> clarity_identity::Audio {
        self.voice.audio()
    }

    /// What the call sent to its worker since the last look.
    pub(crate) fn call_sent(&mut self) -> Vec<clarity_client::voice::VoiceCommand> {
        self.voice.sent()
    }
}

/// A profile in a folder of its own, which goes away with it. Tests never
/// read or change the one of the person who runs them.
#[cfg(test)]
pub(crate) struct Profile {
    pub(crate) store: Store,
    pub(crate) folder: Folder,
}

#[cfg(test)]
pub(crate) struct Folder(std::path::PathBuf);

#[cfg(test)]
impl Profile {
    pub(crate) fn new(name: &str) -> Self {
        let folder = format!("clarity-test-{name}-{}", uuid::Uuid::new_v4());
        let dir = std::env::temp_dir().join(folder);
        let mut store = Store::open_in(&dir).expect("a profile for a test");
        let identity = clarity_identity::Identity::create("Sam", "This computer");
        store.identity = Some(identity.expect("an identity for a test"));
        store.settings.told_name_shows = true;
        Self {
            store,
            folder: Folder(dir),
        }
    }

    /// The friend code of whoever uses this profile.
    pub(crate) fn code(&self) -> String {
        let identity = self.store.identity.as_ref();
        identity.expect("made above").friend_code()
    }
}

#[cfg(test)]
impl std::ops::Deref for Profile {
    type Target = Store;

    fn deref(&self) -> &Store {
        &self.store
    }
}

#[cfg(test)]
impl std::ops::DerefMut for Profile {
    fn deref_mut(&mut self) -> &mut Store {
        &mut self.store
    }
}

#[cfg(test)]
impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
