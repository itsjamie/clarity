//! Conversations without a server, for pictures and tests. [`Groups::demo_chat`] shows every state
//! one can be in, through the same transitions as in the app.
use super::{super::demo::*, *};
use crate::{demo_pictures::gif, gifs, groups::Groups};
use clarity_protocol::{
    DirectState, EmojiReaction, FileKind, Gif, GifPage, GroupMember, GroupRole, Media, MediaKind,
    ReactionCount, ReplyPreview, emoji::categories, media_words,
};
use std::sync::LazyLock;

/// The scenes `groups.chat-…`, without that beginning.
#[cfg(test)]
pub(crate) const SCENES: [&str; 54] = [
    "empty",
    "alone",
    "new-dm",
    "ended",
    "long",
    "words",
    "words-found",
    "crowd",
    "up",
    "older",
    "reply",
    "edit",
    "edit-too-long",
    "edit-lost",
    "delete",
    "mention",
    "too-long",
    "file",
    "file-sending",
    "file-failed",
    "file-refused",
    "files",
    "voice",
    "voice-elsewhere",
    "voice-opening",
    "voice-recording",
    "voice-review",
    "picture",
    "picture-large",
    "picture-failed",
    "video",
    "video-reading",
    "videos",
    "video-loading",
    "video-failed",
    "video-playing",
    "gifs",
    "gifs-gone",
    "gif-panel",
    "gif-search",
    "gif-waiting",
    "gif-none",
    "gif-busy",
    "gif-failed",
    "gif-reply",
    "reactions",
    "sending",
    "emoji",
    "stale",
    "older-failed",
    "failed",
    "denied",
    "results",
    "no-results",
];

const NAMES: [&str; 26] = [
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
    "Xavier Roche",
    "Yusuf Demir",
    "Zofia Nowak",
];

fn code(i: usize) -> String {
    clarity_protocol::code::encode(&[i as u8 + 100; 32])
}

/// Enough people for a list that scrolls.
fn crowd() -> impl Iterator<Item = GroupMember> {
    let people = NAMES.iter().enumerate();
    people.map(|(i, name)| GroupMember {
        code: code(i),
        name: Some((*name).into()),
        role: GroupRole::Member,
        blocked: false,
        online: i % 2 == 0,
        voice_channel_id: None,
    })
}

/// `all` messages from many people. The last `new` of them are that.
fn busy(me: &str, all: usize, new: usize) -> Vec<ChannelMessage> {
    const SAID: [&str; 9] = [
        "Has anybody been on the north side of the lake this year?",
        "Yes, last week. The path is dry again.",
        "Then let's meet at the car park at nine.",
        "Could we make it half past nine? My train gets in at ten past.",
        "Works for me.",
        "I still have a spare sleeping bag, two mats and a lamp. Tell me if you need one of them, \
         and I'll put it in the car on Friday evening.",
        "I'd take the lamp.",
        "Same here, if there is a second one.",
        "Who has the key for the cabin?",
    ];
    let mut page = History::default();
    for i in 0..all {
        // Some write twice in a row.
        let author = match i % 7 {
            3 => me.to_owned(),
            other => code((i - other % 2) * 5 % NAMES.len()),
        };
        let ago = (all - i) as u64 * 4 * MINUTE;
        let message = page.add(&author, ago, SAID[i % SAID.len()]);
        message.id = format!("busy {i}");
        message.unread = Some(i + new >= all);
    }
    page.0
}

/// Everything that is longer than one hopes for.
fn long(me: &str) -> Vec<ChannelMessage> {
    let (leila, max) = (code(11), code(12));
    let mut page = History::default();
    page.add(
        &max,
        DAY + 2 * HOUR,
        "https://maps.example/routes/planner?from=car-park-north&to=cabin-by-the-lake&via=ridge,\
         bridge,old-mill,meadow&layers=contours,shelters,springs&units=metric&departure=saturday",
    );
    let list = "What we need:\n- two gas bottles\n- the large pot\n\n    and the small one\n- salt, \
                because last time there was none";
    page.add(&max, DAY + 2 * HOUR - MINUTE, list).revision = Some(2);
    let answer = "I read it all, and I have only one question about the part where you say that the \
                  bridge is closed for repairs until the end of the month: is there another way \
                  across, or do we have to walk around the whole lake? In that case we should start \
                  an hour earlier, take less with us, and tell the others today.";
    let reply = page.add(&leila, DAY + HOUR, answer);
    reply.reply = Some(ReplyPreview::Visible {
        author: max.clone(),
        excerpt: format!("{}…", &list.replace('\n', " ")[..80]),
    });
    use clarity_protocol::Reaction::*;
    let all = [Like, Love, Laugh, Celebrate, Surprised]
        .into_iter()
        .zip([128, 64, 3, 17, 1]);
    reply.reactions = Some(
        all.map(|(reaction, count)| ReactionCount {
            reaction,
            count,
            mine: count == 64,
        })
        .collect(),
    );
    let name = "Route from the car park to the cabin with all springs and shelters - final (2).png";
    page.add(&leila, 50 * MINUTE, FILE).attachment = file(FileKind::Png, name, 2_940_000);
    let gone = page.add(
        me,
        40 * MINUTE,
        "Donaudampfschifffahrtsgesellschaftskapitänsmütze"
            .repeat(4)
            .as_str(),
    );
    gone.reply = Some(ReplyPreview::Unavailable);
    page.add(&max, 30 * MINUTE, "Here is what I took home.")
        .attachment = Some(clarity_protocol::Attachment::Expired);
    // This server knows only the old five.
    page.0
        .iter_mut()
        .for_each(|message| message.emoji_reactions = None);
    page.0
}

/// Everything in a message that is more than text.
fn words(me: &str, server: &str) -> Vec<ChannelMessage> {
    use Person::*;
    let [mara, dan, priya] = [Mara, Dan, Priya].map(Person::code);
    let mut page = History::default();
    let mut add = |author: &str, ago: u64, said: &str| {
        page.add(author, ago * MINUTE, said).revision = Some(u32::from(author == me));
    };
    add(
        &mara,
        95,
        "The route is on https://maps.example/lake/north-shore. There is more about the lake in \
         https://wiki.example/Lake_(north), and the forecast (https://weather.example/lake) is good.",
    );
    // The first letters of this host are not Latin.
    let false_friend = "Don't open https://\u{440}\u{430}ypal.example/lake, whoever sends it.";
    add(&dan, 80, false_friend);
    add(
        me,
        62,
        &format!(
            "@{mara} can you run `cargo test lake` before `git push`? Then it is on the server."
        ),
    );
    add(
        &dan,
        50,
        "It said this:\n```\n$ cargo test lake\n    Finished in 20.12s\nrunning 3 tests ... ok\n```\n\
         So we can go to the lake.",
    );
    add(
        &priya,
        31,
        &format!("We are here already: {server}/r/lake-7Qm4#Zt8Y2Kd0 Bring the map."),
    );
    add(&priya, 30, "https://media.gifsnap.com/gifs/lake_jump.gif");
    add(me, 12, "🎉🏕️🎉");
    page.0
}

/// A file in each state that it can have.
fn files(me: &str) -> Vec<ChannelMessage> {
    let (mara, dan) = (Person::Mara.code(), Person::Dan.code());
    let mut page = History::default();
    let mut add = |author: &str, ago, said: &str, kind, name: &str, size| {
        page.add(author, ago, said).attachment = file(kind, name, size);
    };
    add(
        &mara,
        3 * HOUR,
        "The lake this morning.",
        FileKind::Jpeg,
        "lake.jpg",
        1_840_000,
    );
    add(
        &mara,
        3 * HOUR - MINUTE,
        FILE,
        FileKind::Png,
        "map.png",
        96_000,
    );
    add(&dan, HOUR, FILE, FileKind::Text, "directions.txt", 1_200);
    add(
        me,
        20 * MINUTE,
        "And the list.",
        FileKind::Text,
        "list.txt",
        900,
    );
    add(me, 10 * MINUTE, FILE, FileKind::Png, "tent.png", 640_000);
    page.0
}

/// Voice messages: one that plays, one that was never played, one that loads and one that can't.
fn voices(me: &str) -> Vec<ChannelMessage> {
    let (mara, dan) = (Person::Mara.code(), Person::Dan.code());
    let mut page = History::default();
    let mut add = |author: &str, ago, milliseconds| {
        let words = media_words(MediaKind::Voice, milliseconds);
        let count = page.0.len() + 1;
        let message = page.add(author, ago, &words);
        message.id = format!("voice {count}");
        message.media = Some(Media::Available {
            kind: MediaKind::Voice,
            name: "Voice message.webm".into(),
            size: 48_000,
            milliseconds,
            width: None,
            height: None,
            waveform: Some(files::posed_bars()),
            poster: false,
            expires_at: now() + 6 * 24 * 3600,
        });
    };
    add(&mara, 3 * HOUR, 1_000);
    add(&mara, 3 * HOUR - MINUTE, 12_400);
    add(&dan, HOUR, 65_000);
    add(me, 20 * MINUTE, 3_400);
    page.0
}

/// A wide video, a tall one that Clarity can't play, and one without a still.
fn videos(me: &str) -> Vec<ChannelMessage> {
    let (mara, dan) = (Person::Mara.code(), Person::Dan.code());
    let mut page = History::default();
    let mut add = |author: &str, ago, said: Option<&str>, name: &str, sides, poster, length| {
        let words = media_words(MediaKind::Video, length);
        let (width, height) = sides;
        page.add(author, ago, said.unwrap_or(&words)).media = Some(Media::Available {
            kind: MediaKind::Video,
            name: name.into(),
            size: length * 600,
            milliseconds: length,
            width: Some(width),
            height: Some(height),
            waveform: None,
            poster,
            expires_at: now() + 5 * DAY,
        });
    };
    let lake = Some("The lake from above.");
    add(&dan, 3 * HOUR, lake, "Lake.webm", (1280, 720), true, 40_000);
    let train = "IMG_2041.mp4";
    add(&mara, HOUR, None, train, (1080, 1920), true, 34_000);
    let own = "Screen recording.webm";
    add(me, 10 * MINUTE, None, own, (1920, 1080), false, 5_000);
    page.0
}

/// A made-up picture on the graphics card.
fn drawn(ctx: &egui::Context, width: u32, height: u32) -> egui::TextureHandle {
    let size = [width as usize, height as usize];
    let pixels = crate::demo_pictures::picture(width, height);
    let image = egui::ColorImage::from_rgba_unmultiplied(size, &pixels);
    ctx.load_texture("demo picture", image, Default::default())
}

/// What the server finds, in every shape. The last one has no small picture.
fn found() -> Vec<Gif> {
    let gif = |(at, (title, width, height)): (usize, (&str, u16, u16))| Gif {
        name: format!("found{at}.gif"),
        title: title.into(),
        width,
        height,
        still: at < 7,
    };
    let all = [
        ("Moon over the lake", 400, 300),
        ("Good night", 300, 300),
        ("Tall trees", 240, 420),
        ("Camping in the rain", 480, 270),
        ("", 320, 240),
        ("See you on Saturday", 640, 200),
        ("Sleepy bear", 300, 260),
        ("Fire crackles", 300, 340),
    ];
    all.into_iter().enumerate().map(gif).collect()
}

/// GIFs of every size, or some that don't come.
fn gifs(me: &str, gone: bool) -> Vec<ChannelMessage> {
    use Person::*;
    let [mara, dan, priya] = [Mara, Dan, Priya].map(Person::code);
    let mut page = History::default();
    let link = |name: &str, about: &str| {
        let name = if gone { "gone" } else { name };
        format!("https://media.gifsnap.com/gifs/{name}.gif#{about}")
    };
    page.add(&mara, HOUR, &link("wide", "640x200-See-you-on-Saturday"));
    page.add(&dan, 40 * MINUTE, &link("small", "60x60-Yes"));
    page.add(&dan, 39 * MINUTE, "The tent is dry again.");
    let night = link("lake", "480x270-Moon-over-the-lake");
    page.add(&priya, 20 * MINUTE, &format!("Good night! {night}"));
    let answer = page.add(me, 5 * MINUTE, "Sleep well 🌙");
    answer.reply = Some(ReplyPreview::Visible {
        author: priya,
        // The server cuts it here.
        excerpt: format!("Good night! {}…", &night[..night.len() - 5]),
    });
    if gone {
        page.add(
            me,
            4 * MINUTE,
            "https://media.gifsnap.com/gifs/slow.gif#200x120",
        );
    }
    page.0
}

/// Emoji in every place that people can write them, also where that makes a name too long.
fn emoji_names(groups: &mut [GroupSnapshot]) {
    let [crew, studio, ..] = groups else {
        return;
    };
    crew.name = "🏕️ Weekend crew 🥾".into();
    studio.name = "👩‍🎨".into();
    let channels = ["1️⃣ general 👋", "🗺️ trail-maps", "📸 photos of 🏔️🏔️🏔️🏔️🏔️"];
    for (channel, name) in crew.channels.iter_mut().zip(channels) {
        channel.name = name.into();
    }
    crew.channels[4].name = "🛋️ Lounge".into();
    // The others are friends, who have the names that you gave them.
    for (member, name) in crew.members[4..].iter_mut().zip(["Tomás Ito 🦊", "🎧"]) {
        member.name = Some(name.into());
    }
}

/// Emoji of every kind: alone, in a line that wraps, in a quote, and beside signs that are text.
fn emoji(me: &str) -> Vec<ChannelMessage> {
    use Person::*;
    let [mara, tomas, priya, ren] = [Mara, Tomas, Priya, Ren].map(Person::code);
    let mut page = History::default();
    page.add(
        &mara,
        HOUR,
        "Sunrise at the lake 🌅 It was cold 🥶 but so worth it ❤️",
    );
    page.add(&tomas, HOUR - 2 * MINUTE, "👍🏽 👩‍🚀 👨‍👩‍👧‍👦 🏳️‍🌈 🧗🏽‍♀️ 🫶🏿 🐈‍⬛ 🇳🇱");
    let vote = "Vote for Saturday: 1️⃣ the ridge 🏔️, 2️⃣ the old mill 🏚️ or 3️⃣ stay in bed 🛌. I'd love \
                the ridge, because half way up there is a hut 🛖 where they make the best pancakes 🥞 \
                with blueberries 🫐 and maple syrup 🍁.";
    let asks = page.add(&priya, 50 * MINUTE, vote);
    use clarity_protocol::Reaction::*;
    let all = [Like, Love, Laugh, Celebrate, Surprised]
        .into_iter()
        .zip([3, 2, 1, 1, 1]);
    asks.emoji_reactions = Some(
        all.map(|(reaction, count)| {
            let by = [me, &tomas, &ren].into_iter().take(count);
            EmojiReaction {
                emoji: reaction.emoji().into(),
                by: by.map(str::to_owned).collect(),
            }
        })
        .collect(),
    );
    let answer = page.add(me, 40 * MINUTE, "The ridge 🥾🥾🥾");
    answer.reply = Some(ReplyPreview::Visible {
        author: priya,
        excerpt: vote.into(),
    });
    page.add(
        &ren,
        30 * MINUTE,
        "Text: ♥ © ™ ☺ ✈ 1 # and with a sign: ♥️ ©️ ™️ ☺️ ✈️ 1️⃣ #️⃣",
    );
    page.0
}

/// What a message says that is only a file.
const FILE: &str = clarity_client::presence::FILE_CAPTION;

/// A message with as many reactions as there can be, one on its way, and one that went back.
fn reactions(me: &str) -> Vec<ChannelMessage> {
    use Person::*;
    let [mara, dan, priya] = [Mara, Dan, Priya].map(Person::code);
    let many: Vec<_> = (0..12).map(code).collect();
    let many: Vec<_> = many.iter().map(String::as_str).collect();
    let mut page = History::default();
    let all: Vec<_> = categories()[0].emoji.iter().take(20).collect();
    let all: Vec<_> = all.iter().map(|one| (one.text, &many[..1])).collect();
    page.add(&dan, HOUR, "Which face is the group's?")
        .emoji_reactions = reacted(&all);
    page.add(&priya, 50 * MINUTE, "Saturday at nine, at the car park.")
        .emoji_reactions = reacted(&[("👍", &many), ("❤️", &[me, &mara, &dan]), ("🥾", &[&dan])]);
    page.add(&mara, 40 * MINUTE, "I'll bring the lamp.")
        .emoji_reactions = reacted(&[("🙏", &[&dan])]);
    page.add(&dan, 30 * MINUTE, "And I found the pegs.");
    page.0
}

/// An answer that never comes.
pub(super) fn never<T>() -> oneshot::Receiver<T> {
    let (tx, rx) = oneshot::channel();
    std::mem::forget(tx);
    rx
}

impl Chats {
    /// None while something else is open.
    #[cfg(test)]
    pub(in crate::groups) fn access(&self, group: &str, channel: &str) -> Option<Access> {
        let chat = self.open.as_ref().filter(|chat| chat.is(group, channel))?;
        Some(chat.access)
    }

    /// The open conversation reads as soon as it can.
    #[cfg(test)]
    pub(in crate::groups) fn wants_read(&self) -> bool {
        let now = Instant::now();
        let chat = self.open.as_ref();
        let next = chat.and_then(|chat| chat.automatic(true, now));
        next.is_some_and(|(due, _)| due <= now)
    }

    pub(in crate::groups) fn demo_link(&mut self, link: Link<Socket>) {
        self.link = link;
    }

    /// The server sends these for the open conversation.
    pub(in crate::groups) fn answer(&mut self, messages: Vec<ChannelMessage>) {
        self.demo_reply(Request::Read(None), messages, false);
    }

    fn demo_reply(&mut self, request: Request, messages: Vec<ChannelMessage>, has_older: bool) {
        let Some(chat) = &mut self.open else { return };
        let reply = GroupReply::Messages {
            group_id: chat.group.clone(),
            channel_id: chat.channel.clone(),
            messages,
            has_older,
            activity: None,
            ack: None,
        };
        if chat.begin(request, never()).is_some() {
            chat.finish(Ok(reply), Instant::now());
        }
    }

    pub(in crate::groups) fn demo_search(&mut self, term: &str) {
        let Some(chat) = &mut self.open else { return };
        // It stays there after Enter.
        chat.cursor = Cursor::Search;
        let messages = chat.state.page().map_or(vec![], |page| {
            let hit = |message: &&ChannelMessage| message.body.contains(term);
            page.messages.iter().filter(hit).cloned().collect()
        });
        self.demo_reply(Request::Search(term.into(), None), messages, false);
    }

    pub(in crate::groups) fn demo_draft(&mut self, draft: &str) {
        if let Some(chat) = &mut self.open {
            chat.draft = draft.into();
        }
    }

    pub(in crate::groups) fn demo_unsent(&mut self, body: &str) {
        self.demo_draft(body);
        let Some(chat) = &mut self.open else { return };
        chat.post();
        if let Some(request) = chat.chosen()
            && chat.begin(request, never()).is_some()
        {
            chat.finish(Err(GroupError::Unavailable), Instant::now());
        }
    }

    /// The pictures and the stills of the open conversation, oldest first.
    fn demo_pictures(&self) -> Vec<pictures::Shared> {
        let Some(chat) = &self.open else {
            return vec![];
        };
        let page = chat.state.page();
        let messages = page.into_iter().flat_map(|page| &page.messages);
        let shared = messages.filter_map(|message| {
            let file = files::Enclosed::of(message)?;
            file.pictured().then(|| pictures::Shared {
                at: pictures::At {
                    group: chat.group.clone(),
                    channel: chat.channel.clone(),
                },
                id: message.id.clone(),
                file,
            })
        });
        shared.collect()
    }
}

impl Groups {
    /// The first picture of the open conversation, as if it was just loaded.
    pub(in crate::groups) fn demo_preview(&mut self, picture: egui::TextureHandle) {
        if let Some(first) = self.chats.demo_pictures().first() {
            self.pictures.put(first, Ok(picture));
        }
    }

    /// The first two pictures of the scene with files. One is there, and one can't be shown.
    fn demo_files(&mut self, ctx: &egui::Context) {
        let shared = self.chats.demo_pictures();
        let small = drawn(ctx, 384, 256);
        for (own, small) in shared.iter().zip([Ok(small), Err(GroupError::Invalid)]) {
            self.pictures.put(own, small);
        }
    }

    /// The wide video and the tall one.
    fn demo_stills(&mut self, ctx: &egui::Context) {
        let shared = self.chats.demo_pictures();
        for (own, (width, height)) in shared.iter().zip([(640, 360), (360, 640)]) {
            self.pictures.put(own, Ok(drawn(ctx, width, height)));
        }
    }

    /// The picture of #general, opened in the whole window.
    fn demo_viewer(&mut self, ctx: &egui::Context, scene: &str) {
        let shared = self.chats.demo_pictures().swap_remove(0);
        let mut viewer = viewer::Viewer::new(shared, "cabin-lake.png", "412 KB".into());
        viewer.answer(match scene {
            "picture-failed" => Err("Can't reach the server. Try again."),
            _ => Ok(drawn(ctx, 2000, 1250)),
        });
        if scene == "picture-large" {
            viewer.enlarge();
        }
        self.viewer = Some(viewer);
    }

    /// Shows one of [`SCENES`]. False when it is none of them.
    pub(in crate::groups) fn demo_chat(&mut self, ctx: &egui::Context, scene: &str) -> bool {
        const PLANS: &str = "cabin-weekend-in-september-planning";
        let me = self.me.to_string();
        // The page is there before somebody does something on it.
        self.in_view = true;
        self.take_cursor();
        // How many messages in #general are new.
        let new = match scene {
            "crowd" => Some(137),
            "up" => Some(3),
            "older" | "older-failed" | "results" => Some(0),
            _ => None,
        };
        if new.is_some() || scene == "long" {
            self.change_demo(|crew| {
                crew.members.extend(crowd());
                if let Some(new) = new {
                    // The server counts no further.
                    crew.channels[0].unread = Some(new.min(100));
                    crew.channels[0].mentions = Some(new.min(1));
                }
            });
        }
        if scene == "alone" {
            // As a group is right after it was made.
            self.change_demo(|crew| {
                crew.members.retain(|member| member.code == me);
                crew.channels
                    .retain(|channel| ["general", "Lounge"].contains(&channel.name.as_str()));
                crew.channels[0].unread = Some(0);
            });
        }
        match scene {
            "emoji" => {
                let mut groups = self.roster().to_vec();
                emoji_names(&mut groups);
                self.confirm(groups, None, Instant::now());
            }
            "new-dm" => self.open_direct("dm-mara"),
            "ended" => {
                self.open_direct("dm-mara");
                self.end_demo("dm-mara");
                return true;
            }
            "empty" | "long" | "words" | "words-found" | "failed" | "denied" => {
                self.open_channel(CREW, PLANS);
            }
            _ => {}
        }
        match (scene, new) {
            ("empty" | "alone" | "new-dm", _) => self.chats.answer(vec![]),
            ("long", _) => self.chats.answer(long(&me)),
            ("words" | "words-found", _) => {
                let server = self.owner.as_ref().map_or("", |(server, _)| server);
                self.chats.answer(words(&me, server));
            }
            ("files", _) => self.chats.answer(files(&me)),
            ("voice" | "voice-elsewhere", _) => {
                self.chats.answer(voices(&me));
                self.playing.posed(ctx, CREW, "general", "voice 1");
            }
            ("videos" | "video-loading" | "video-failed" | "video-playing", _) => {
                self.chats.answer(videos(&me));
            }
            ("reactions", _) => self.chats.answer(reactions(&me)),
            ("gifs" | "gifs-gone", _) => {
                self.chats.answer(gifs(&me, scene == "gifs-gone"));
            }
            ("emoji", _) => self.chats.answer(emoji(&me)),
            (_, Some(new)) => {
                // The server sends 100 at a time.
                let all = if new > 100 { 200 } else { 100 };
                let page = busy(&me, all, new as usize);
                self.chats.demo_reply(Request::Read(None), page, true);
            }
            _ => {}
        }
        match scene {
            "files" => self.demo_files(ctx),
            "videos" | "video-loading" | "video-failed" | "video-playing" => self.demo_stills(ctx),
            "picture" | "picture-large" | "picture-failed" => self.demo_viewer(ctx, scene),
            "voice-elsewhere" => {
                self.open_channel(CREW, PLANS);
                self.chats.answer(vec![]);
            }
            "results" | "words-found" => self.chats.demo_search("lake"),
            "no-results" => self.chats.demo_search("umbrella"),
            _ => {}
        }
        if scene.starts_with("gif") {
            self.demo_gifs(scene);
        }
        let chat = self.chats.open.as_mut();
        chat.is_some_and(|chat| chat.pose(ctx, scene, &me))
    }

    fn demo_gifs(&mut self, scene: &str) {
        self.change_demo(|crew| crew.gifs = Some(gifs::DEMO.into()));
        static FILMS: LazyLock<[Vec<u8>; 3]> =
            LazyLock::new(|| [(480, 270), (640, 200), (60, 60)].map(|(w, h)| gif(w, h)));
        let [lake, wide, small] = &*FILMS;
        for (name, film) in [("lake.gif", lake), ("wide.gif", wide), ("small.gif", small)] {
            self.gifs.pose(name, Some(film.clone()));
        }
        self.gifs.pose("gone.gif", None);
        for found in found() {
            // One of them is broken.
            let film = (found.title != "Good night").then(|| lake.clone());
            self.gifs.pose(&found.name, film);
        }
        let page = |gifs| Some(Ok(GifPage { gifs, next: None }));
        let (text, answer) = match scene {
            "gif-panel" | "gif-reply" => ("", page(found())),
            "gif-search" => ("moon", page(found().split_off(3))),
            "gif-waiting" => ("", None),
            "gif-none" => ("a very particular otter", page(vec![])),
            "gif-busy" => ("moon", Some(Err(true))),
            "gif-failed" => ("moon", Some(Err(false))),
            _ => return,
        };
        self.gifs.pose_panel(text, answer);
    }

    /// The other person ends this conversation.
    pub(crate) fn end_demo(&mut self, id: &str) {
        let mut groups = self.roster().to_vec();
        let direct = groups.iter_mut().find(|group| group.id == id);
        if let Some(direct) = direct.and_then(|group| group.direct.as_mut()) {
            direct.state = DirectState::Archived;
            direct.ended_at = Some(now());
        }
        self.confirm(groups, None, Instant::now());
    }
}

impl Conversation {
    fn pose(&mut self, ctx: &egui::Context, scene: &str, me: &str) -> bool {
        let long_ago = |seconds| {
            let now = Instant::now();
            now.checked_sub(Duration::from_secs(seconds)).unwrap_or(now)
        };
        let message = |chat: &Self, i: usize| {
            let page = chat.state.page().expect("a page");
            page.messages[i].clone()
        };
        let scroll_to = |chat: &mut Self, id: &str| {
            let page = chat.state.page_mut().expect("a page");
            page.scroll.show(id);
        };
        match scene {
            "empty" | "alone" | "new-dm" | "long" | "words" | "words-found" | "crowd"
            | "voice-elsewhere" | "results" | "no-results" | "picture" | "picture-large"
            | "picture-failed" | "gifs" | "gifs-gone" => {}
            scene if scene.starts_with("gif-") => {
                self.draft = "And bring the lamp".into();
                if scene == "gif-reply" {
                    let asked = message(self, 4);
                    self.reply.select(&asked);
                }
            }
            "up" => scroll_to(self, "busy 40"),
            "older" | "older-failed" => {
                scroll_to(self, "busy 0");
                let older = self.state.page().and_then(Page::older);
                self.begin(older.expect("more"), never());
                if scene == "older-failed" {
                    self.finish(Err(GroupError::Unavailable), Instant::now());
                }
            }
            "reply" => {
                let asked = message(self, 8);
                self.reply.select(&asked);
                self.draft = "I have two card games and".into();
            }
            "edit" | "edit-too-long" | "delete" => {
                let own = message(self, 7);
                self.change.start(&own, me, scene != "delete");
                self.cursor = Cursor::Edit;
                if let Change::Editing { body, .. } = &mut self.change {
                    *body = match scene {
                        "edit" => "Looks good. I added a first aid kit and a lamp.".into(),
                        _ => "And one more thing. ".repeat(160),
                    };
                }
            }
            "edit-lost" => {
                let lost = "Looks good. I added a first aid kit and a lamp.";
                self.change = Change::Changed(Some(lost.into()));
            }
            "mention" => self.draft = "I think that was @".into(),
            "too-long" => self.draft = "And one more thing. ".repeat(160),
            "file" => {
                self.files = files::Files::with_file("cabin-map.png");
                self.draft = "The key is under the blue stone.".into();
            }
            "file-sending" => {
                self.files = files::Files::sending("cabin-map.png", "The key is there.");
            }
            "file-failed" => {
                self.files = files::Files::failed("cabin-map.png", "The key is there.");
            }
            "file-refused" => self.files = files::Files::refused(),
            "voice" => {
                let page = self.state.page().expect("a page");
                self.files = files::Files::hearing(&page.messages);
            }
            "voice-recording" => {
                self.files = files::Files::recording(ctx);
                self.cursor = Cursor::Composer;
            }
            "voice-opening" => self.files = files::Files::opening(ctx),
            "voice-review" => self.files = files::Files::recorded_voice(),
            "files" => {
                let page = self.state.page().expect("a page");
                self.files = files::Files::saves(&page.messages);
            }
            "video" | "video-reading" => {
                self.files = files::Files::with_video(ctx, scene == "video");
            }
            "videos" | "video-loading" | "video-failed" | "video-playing" => {
                let page = self.state.page().expect("a page");
                self.files = files::Files::with_videos(&page.messages, scene);
            }
            "reactions" => {
                let wish = |i: usize, emoji: &str| Wish {
                    message: message(self, i).id,
                    emoji: emoji.into(),
                    active: true,
                };
                let (fails, waits) = (wish(2, "💡"), wish(3, "🎉"));
                self.reactions.press(fails.clone(), false, None);
                self.reactions.refused(&fails, GroupError::Unavailable);
                self.reactions.press(waits, false, None);
            }
            "sending" | "emoji" => {
                let (first, then) = match scene {
                    "sending" => ("The tent fits four.", "And I found the pegs."),
                    _ => ("The tent ⛺ fits four 👨‍👩‍👧‍👦", "And I found the pegs 🪵"),
                };
                self.draft = first.into();
                self.post();
                let first = self.chosen().expect("a message");
                self.begin(first, never());
                self.outbox[0].since = long_ago(3);
                self.draft = then.into();
                self.post();
                if scene == "emoji" {
                    self.draft = "Don't forget the 🧦 and the 🧴, or 🦟🦟🦟 will".into();
                }
            }
            "stale" => {
                self.begin(Request::Refresh(None), never());
                if let State::Pending { since, .. } = &mut self.state {
                    *since = long_ago(3);
                }
            }
            "failed" | "denied" => {
                self.begin(Request::Read(None), never());
                let why = match scene {
                    "failed" => GroupError::Unavailable,
                    _ => GroupError::Forbidden,
                };
                self.finish(Err(why), Instant::now());
            }
            _ => return false,
        }
        true
    }
}
