use super::*;
use crate::groups::snapshot::{backup, restore, verify_archive};
use clarity_protocol::{EmojiReaction, Reaction, ReactionCount, emoji};

const FOX: &str = "\u{1f98a}";
const TEA: &str = "\u{1f375}";
const THUMB: &str = "\u{1f44d}";
const HEART: &str = "\u{2764}\u{fe0f}";
const LAUGH: &str = "\u{1f602}";
const PARTY: &str = "\u{1f389}";
const GASP: &str = "\u{1f62e}";

/// One emoji and the people who chose it, by their number in the test.
fn chip(emoji: &str, people: &[u8]) -> EmojiReaction {
    EmojiReaction {
        emoji: emoji.into(),
        by: people.iter().map(|n| identity(*n)).collect(),
    }
}

impl Channel {
    /// Posts and returns the id of the new message.
    fn say(&self, db: &mut Store, n: u8, body: &str) -> String {
        let (messages, _) = page(db.act(n, self.post(body)).unwrap());
        messages.last().unwrap().id.clone()
    }
    fn put(&self, id: &str, emoji: &str, active: bool) -> GroupCommand {
        React {
            group_id: self.group.clone(),
            channel_id: self.id.clone(),
            message_id: id.into(),
            emoji: emoji.into(),
            active,
            before: None,
            query: None,
        }
    }
    fn message(&self, db: &mut Store, n: u8, id: &str) -> ChannelMessage {
        let (messages, _) = page(db.act(n, self.history(None)).unwrap());
        messages.into_iter().find(|m| m.id == id).unwrap()
    }
    fn chips(&self, db: &mut Store, n: u8, id: &str) -> Vec<EmojiReaction> {
        self.message(db, n, id).emoji_reactions.unwrap()
    }
    /// Runs a command and returns the readers who hear of a change here.
    fn heard(
        &self,
        db: &mut Store,
        [account, device]: Reader,
        command: GroupCommand,
        readers: &[Reader],
    ) -> Vec<Reader> {
        let root = (account != device).then(|| key(account));
        let (code, key, online) = (identity(device), [device; 32], Online::default());
        let commit = db.execute_as(&code, &key, root.as_deref(), command, 100, &online);
        let update = commit.unwrap().update;
        let update = update.filter(|update| update.channels.contains(&self.id));
        let hears = |reader: &Reader| {
            let update = update.as_ref();
            update.is_some_and(|update| update.reaches(&reader.map(identity)))
        };
        readers.iter().copied().filter(hears).collect()
    }
}

/// An account, and the device it uses.
type Reader = [u8; 2];

fn count(db: &Store, table: &str) -> usize {
    db.0.query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0))
        .unwrap()
}

#[test]
fn everybody_sees_who_chose_which_emoji_with_the_oldest_reaction_first() {
    let mut db = Store::memory();
    let chat = Channel::create(&mut db);
    db.add(2, &chat.group);
    db.add(3, &chat.group);
    let id = chat.say(&mut db, 1, "Friday");
    assert_eq!(chat.chips(&mut db, 1, &id), []);
    for (n, emoji) in [(2, FOX), (1, THUMB), (3, FOX), (2, THUMB), (2, TEA)] {
        let answer = db.act(n, chat.put(&id, emoji, true)).unwrap();
        assert_eq!(answer, db.act(n, chat.history(None)).unwrap());
    }
    let all = [chip(FOX, &[2, 3]), chip(THUMB, &[1, 2]), chip(TEA, &[2])];
    for n in 1..=3 {
        assert_eq!(chat.chips(&mut db, n, &id), all);
    }
    // Adding again and taking back what is not there change nothing.
    db.act(2, chat.put(&id, FOX, true)).unwrap();
    db.act(3, chat.put(&id, TEA, false)).unwrap();
    db.act(1, chat.put(&id, PARTY, false)).unwrap();
    assert_eq!(chat.chips(&mut db, 1, &id), all);
    // Taking back only concerns that emoji of that person.
    db.act(2, chat.put(&id, FOX, false)).unwrap();
    db.act(2, chat.put(&id, THUMB, false)).unwrap();
    let left = [chip(THUMB, &[1]), chip(FOX, &[3]), chip(TEA, &[2])];
    assert_eq!(chat.chips(&mut db, 1, &id), left);
    // An emoji that was gone starts at the end.
    db.act(3, chat.put(&id, FOX, false)).unwrap();
    db.act(2, chat.put(&id, FOX, true)).unwrap();
    let again = [chip(THUMB, &[1]), chip(TEA, &[2]), chip(FOX, &[2])];
    assert_eq!(chat.chips(&mut db, 1, &id), again);
    assert_eq!(chat.unread(&mut db, 2), 1);
}

#[test]
fn only_emoji_of_the_list_can_be_reactions() {
    let mut db = Store::memory();
    let chat = Channel::create(&mut db);
    let id = chat.say(&mut db, 1, "Friday");
    for other in [
        "",
        "a",
        "like",
        "\u{1f44d}\u{1f44d}",
        "\u{1f44d}\u{1f3fd}",
        "\u{1f1e9}\u{1f1ea}",
        "\u{2764}",
    ] {
        for active in [true, false] {
            let refused = db.act(1, chat.put(&id, other, active));
            assert_eq!(refused, Err(GroupError::Invalid), "{other:?}");
        }
    }
    assert_eq!(count(&db, "reactions"), 0);
    // Each of them fits and comes back as it was.
    let list = emoji::categories().iter().flat_map(|c| &c.emoji);
    let mut insert =
        db.0.prepare(
            "INSERT INTO reactions(sequence,group_id,account,signer,emoji)
             SELECT sequence,?1,?2,?2,?3 FROM channel_messages",
        )
        .unwrap();
    for emoji in list.clone() {
        insert
            .execute([&chat.group, &identity(1), emoji.text])
            .unwrap();
    }
    drop(insert);
    let kept: Vec<_> = list.map(|emoji| chip(emoji.text, &[1])).collect();
    assert_eq!(chat.chips(&mut db, 1, &id), kept);
}

/// Twenty different emoji without the five old choices, and one more.
fn food() -> Vec<&'static str> {
    let food = emoji::categories()
        .iter()
        .find(|c| c.name == "Food & Drink");
    food.unwrap().emoji[..21].iter().map(|e| e.text).collect()
}

#[test]
fn twenty_emoji_fit_under_a_message_and_joining_one_of_them_always_works() {
    let mut db = Store::memory();
    let chat = Channel::create(&mut db);
    db.add(2, &chat.group);
    db.add(3, &chat.group);
    let id = chat.say(&mut db, 1, "Dinner?");
    let food = food();
    db.act(1, chat.react(&id, Reaction::Like, true)).unwrap();
    db.act(2, chat.react(&id, Reaction::Like, true)).unwrap();
    for (i, emoji) in food[..19].iter().enumerate() {
        db.act(1 + (i % 2) as u8, chat.put(&id, emoji, true))
            .unwrap();
    }
    let full = chat.message(&mut db, 1, &id);
    assert_eq!(full.emoji_reactions.as_ref().unwrap().len(), 20);
    for command in [
        chat.put(&id, food[19], true),
        // The other person's thumb stays, so this would be the twenty-first.
        chat.react(&id, Reaction::Love, true),
    ] {
        assert_eq!(db.act(2, command), Err(GroupError::LimitReached));
    }
    assert_eq!(chat.message(&mut db, 1, &id), full);
    for emoji in [THUMB, food[0], food[18]] {
        db.act(3, chat.put(&id, emoji, true)).unwrap();
    }
    db.act(3, chat.put(&id, food[19], false)).unwrap();
    let chips = chat.chips(&mut db, 1, &id);
    assert_eq!(chips.len(), 20);
    assert_eq!(chips[0], chip(THUMB, &[1, 2, 3]));
    // Room comes back with the last person who had an emoji.
    db.act(2, chat.put(&id, food[1], false)).unwrap();
    db.act(2, chat.put(&id, food[19], true)).unwrap();
    assert_eq!(
        db.act(2, chat.put(&id, food[20], true)),
        Err(GroupError::LimitReached)
    );
    // An old choice that nobody else has makes room for the next one.
    for n in [1, 3] {
        db.act(n, chat.put(&id, THUMB, false)).unwrap();
    }
    db.act(2, chat.react(&id, Reaction::Love, true)).unwrap();
    let chips = chat.chips(&mut db, 1, &id);
    assert_eq!((chips.len(), &chips[19]), (20, &chip(HEART, &[2])));
}

#[test]
fn a_block_between_two_people_shows_a_third_neither_more_emoji_nor_a_refusal() {
    let mut db = Store::memory();
    let chat = Channel::create(&mut db);
    for n in 2..=4 {
        db.add(n, &chat.group);
    }
    let id = chat.say(&mut db, 1, "Dinner?");
    let food = food();
    for emoji in &food[..20] {
        db.act(2, chat.put(&id, emoji, true)).unwrap();
    }
    for code in [3, 4].map(identity) {
        db.act(2, Block { code }).unwrap();
    }
    // These two do not know that somebody else used up the room.
    db.act(4, chat.put(&id, food[20], true)).unwrap();
    db.act(3, chat.put(&id, food[20], true)).unwrap();
    db.act(3, chat.put(&id, food[0], true)).unwrap();
    let own = [chip(food[20], &[4, 3]), chip(food[0], &[3])];
    assert_eq!(chat.chips(&mut db, 3, &id), own);
    let seen = chat.chips(&mut db, 1, &id);
    assert_eq!((seen.len(), &seen[0]), (20, &chip(food[0], &[2, 3])));
    assert!(seen.iter().all(|r| r.emoji != food[20]));
    let new = db.act(1, chat.put(&id, food[20], true));
    assert_eq!(new, Err(GroupError::LimitReached));
    // One's own stay in sight, or nobody could take them back.
    for code in [3, 4].map(identity) {
        db.act(2, Unblock { code }).unwrap();
    }
    let seen = chat.chips(&mut db, 3, &id);
    assert_eq!((seen.len(), &seen[20]), (21, &own[0]));
    // It has its place once there is room.
    db.act(2, chat.put(&id, food[1], false)).unwrap();
    assert_eq!(chat.chips(&mut db, 1, &id)[19], own[0]);
}

#[test]
fn blocking_a_device_of_ones_own_makes_no_room_for_more_emoji() {
    let mut db = Store::memory();
    let chat = Channel::create(&mut db);
    db.add(2, &chat.group);
    db.act(2, link(4)).unwrap();
    let id = chat.say(&mut db, 1, "Dinner?");
    let food = food();
    for emoji in &food[..20] {
        db.delegated(4, 2, chat.put(&id, emoji, true)).unwrap();
    }
    for (blocker, target) in [(2, 4), (4, 2)] {
        if blocker == 4 {
            db.add(4, &chat.group);
        }
        let code = identity(target);
        db.act(blocker, Block { code: code.clone() }).unwrap();
        assert_eq!(chat.chips(&mut db, 2, &id).len(), 20);
        for one_more in [
            db.act(2, chat.put(&id, food[20], true)),
            db.delegated(4, 2, chat.put(&id, food[20], true)),
        ] {
            assert_eq!(one_more, Err(GroupError::LimitReached));
        }
        db.act(blocker, Unblock { code }).unwrap();
    }
}

#[test]
fn a_block_hides_reactions_in_both_directions_and_by_device() {
    let mut db = Store::memory();
    let chat = Channel::create(&mut db);
    for n in [2, 3] {
        db.add(n, &chat.group);
    }
    db.act(2, link(4)).unwrap();
    db.act(3, link(5)).unwrap();
    let id = chat.say(&mut db, 1, "Friday");
    db.delegated(4, 2, chat.put(&id, FOX, true)).unwrap();
    db.act(2, chat.put(&id, TEA, true)).unwrap();
    db.act(3, chat.put(&id, FOX, true)).unwrap();
    // A linked device reacts for its account, which can also take it back.
    let all = [chip(FOX, &[2, 3]), chip(TEA, &[2])];
    assert_eq!(chat.chips(&mut db, 1, &id), all);
    let by_device = |db: &mut Store, device, root| {
        let reply = db.delegated(device, root, chat.history(None)).unwrap();
        page(reply).0.remove(0).emoji_reactions.unwrap()
    };
    let second = vec![chip(FOX, &[2]), chip(TEA, &[2])];
    let third = vec![chip(FOX, &[3])];
    for (blocker, target, second, third) in [
        // An account hides an account, whichever of the two did it.
        (3, 2, second.clone(), third.clone()),
        (2, 3, second.clone(), third),
        // Only what that device did is hidden, also that it was the first.
        (3, 4, all.to_vec(), vec![chip(TEA, &[2]), chip(FOX, &[3])]),
    ] {
        let code = identity(target);
        db.act(blocker, Block { code: code.clone() }).unwrap();
        assert_eq!(chat.chips(&mut db, 1, &id), all);
        assert_eq!(chat.chips(&mut db, 2, &id), second);
        assert_eq!(chat.chips(&mut db, 3, &id), third);
        assert_eq!(by_device(&mut db, 5, 3), third);
        db.act(blocker, Unblock { code }).unwrap();
    }
    // The reading device can be the one that is blocked.
    let code = identity(4);
    db.act(3, Block { code: code.clone() }).unwrap();
    assert_eq!(by_device(&mut db, 4, 2), second);
    db.act(3, Unblock { code }).unwrap();
    db.act(2, chat.put(&id, FOX, false)).unwrap();
    assert_eq!(by_device(&mut db, 4, 2), [chip(TEA, &[2]), chip(FOX, &[3])]);
}

#[test]
fn installed_clients_and_new_ones_share_the_five_old_choices() {
    use Reaction::*;
    let mut db = Store::memory();
    let chat = Channel::create(&mut db);
    db.add(2, &chat.group);
    let id = chat.say(&mut db, 1, "Friday");
    let counted = |reaction, count, mine| ReactionCount {
        reaction,
        count,
        mine,
    };
    db.act(1, chat.react(&id, Like, true)).unwrap();
    for emoji in [GASP, FOX, HEART, THUMB, LAUGH, PARTY] {
        db.act(2, chat.put(&id, emoji, true)).unwrap();
    }
    let counts = |db: &mut Store, n| chat.message(db, n, &id).reactions.unwrap();
    let mut all = vec![
        counted(Celebrate, 1, true),
        counted(Laugh, 1, true),
        counted(Like, 2, true),
        counted(Love, 1, true),
        counted(Surprised, 1, true),
    ];
    assert_eq!(counts(&mut db, 2), all);
    for count in &mut all {
        count.mine = count.reaction == Like;
    }
    assert_eq!(counts(&mut db, 1), all);
    // The old command knows one choice per person. It takes back the other
    // ones of the five, and leaves everything else alone.
    db.act(2, chat.react(&id, Love, true)).unwrap();
    let chosen = [chip(THUMB, &[1]), chip(FOX, &[2]), chip(HEART, &[2])];
    assert_eq!(chat.chips(&mut db, 1, &id), chosen);
    assert_eq!(
        counts(&mut db, 2),
        [counted(Like, 1, false), counted(Love, 1, true)]
    );
    // Taking back a choice that is not there leaves the one that is.
    db.act(2, chat.react(&id, Laugh, false)).unwrap();
    assert_eq!(chat.chips(&mut db, 1, &id), chosen);
    db.act(2, chat.react(&id, Love, false)).unwrap();
    assert_eq!(
        chat.chips(&mut db, 1, &id),
        [chip(THUMB, &[1]), chip(FOX, &[2])]
    );
}

#[test]
fn reactions_stay_through_an_edit_and_go_with_the_message_or_the_person() {
    let mut db = Store::memory();
    let chat = Channel::create(&mut db);
    db.add(2, &chat.group);
    db.add(3, &chat.group);
    let first = chat.say(&mut db, 1, "first");
    let second = chat.say(&mut db, 1, "second");
    for id in [&first, &second] {
        for n in 1..=3 {
            db.act(n, chat.put(id, FOX, true)).unwrap();
        }
    }
    db.act(1, chat.edit(&first, 0, "changed")).unwrap();
    db.act(1, chat.edit(&first, 1, "changed again")).unwrap();
    assert_eq!(chat.chips(&mut db, 2, &first), [chip(FOX, &[1, 2, 3])]);
    db.act(1, chat.delete(&first, 2)).unwrap();
    assert_eq!(count(&db, "reactions"), 3);
    assert_eq!(
        db.act(2, chat.put(&first, FOX, true)),
        Err(GroupError::NotFound)
    );
    let leave = Leave {
        group_id: chat.group.clone(),
    };
    db.act(3, leave).unwrap();
    assert_eq!(chat.chips(&mut db, 2, &second), [chip(FOX, &[1, 2])]);
    db.configure_history(1).unwrap();
    chat.say(&mut db, 2, "third");
    assert_eq!(count(&db, "reactions"), 0);
}

#[test]
fn nothing_is_stored_about_a_reaction_that_was_taken_back() {
    let mut db = Store::memory();
    let chat = Channel::create(&mut db);
    db.add(2, &chat.group);
    let id = chat.say(&mut db, 1, "Friday");
    let everything = |db: &Store| {
        let tables = "SELECT name FROM sqlite_schema WHERE type='table'";
        let names: Vec<String> = rows(&db.0, tables, [], |r| r.get(0)).unwrap();
        let rows = names.into_iter().map(|name| (count(db, &name), name));
        rows.collect::<Vec<_>>()
    };
    let before = everything(&db);
    for n in [1, 2] {
        db.act(n, chat.put(&id, FOX, true)).unwrap();
        assert_ne!(everything(&db), before);
        db.act(n, chat.put(&id, FOX, false)).unwrap();
        assert_eq!(everything(&db), before);
    }
}

#[test]
fn a_reaction_needs_the_same_access_as_before_and_a_failure_leaves_nothing() {
    let mut db = Store::memory();
    let chat = Channel::create(&mut db);
    for n in [2, 3] {
        db.add(n, &chat.group);
    }
    db.act(2, link(4)).unwrap();
    db.act(3, link(5)).unwrap();
    let id = chat.say(&mut db, 1, "Friday");
    let react = chat.put(&id, FOX, true);
    let voice = Channel {
        id: db.groups(1)[0].channels[1].id.clone(),
        group: chat.group.clone(),
    };
    let elsewhere = Channel::create(&mut db);
    for (n, command, error) in [
        (6, react.clone(), GroupError::Forbidden),
        (1, chat.put("missing", FOX, true), GroupError::NotFound),
        (1, voice.put(&id, FOX, true), GroupError::NotFound),
        (1, elsewhere.put(&id, FOX, true), GroupError::NotFound),
    ] {
        assert_eq!(db.act(n, command), Err(error));
    }
    // The author and the reader can hide from each other, also by device.
    for (blocker, target) in [(1, 2), (2, 1), (1, 4)] {
        let code = identity(target);
        db.act(blocker, Block { code: code.clone() }).unwrap();
        let hidden = db.delegated(4, 2, react.clone());
        assert_eq!(hidden, Err(GroupError::NotFound));
        db.act(blocker, Unblock { code }).unwrap();
    }
    let ban = Ban {
        group_id: chat.group.clone(),
        code: identity(4),
    };
    db.add(4, &chat.group);
    db.act(1, ban).unwrap();
    assert_eq!(
        db.delegated(4, 2, react.clone()),
        Err(GroupError::Forbidden)
    );
    db.act(3, RevokeDevice { public_key: key(5) }).unwrap();
    assert_eq!(
        db.delegated(5, 3, react.clone()),
        Err(GroupError::Forbidden)
    );
    // The answer cannot be read, so the reaction does not happen either.
    let mut lost = react;
    if let React { before, .. } = &mut lost {
        *before = Some("missing".into());
    }
    assert_eq!(db.act(1, lost), Err(GroupError::NotFound));
    assert_eq!(count(&db, "reactions"), 0);
}

#[test]
fn the_answer_to_a_reaction_is_the_page_it_was_made_on() {
    let mut db = Store::memory();
    let chat = Channel::create(&mut db);
    let ids: Vec<_> = (0..32)
        .map(|n| chat.say(&mut db, 1, &format!("Note {n}")))
        .collect();
    for search in [None, Some("note 1".to_owned())] {
        let mut command = chat.put(&ids[1], FOX, true);
        if let React { before, query, .. } = &mut command {
            *before = Some(ids[12].clone());
            *query = search.clone();
        }
        let same = match search {
            None => chat.history(Some(ids[12].clone())),
            Some(query) => SearchMessages {
                group_id: chat.group.clone(),
                channel_id: chat.id.clone(),
                before: Some(ids[12].clone()),
                query,
            },
        };
        let answer = db.act(1, command).unwrap();
        assert_eq!(answer, db.act(1, same).unwrap());
        let (messages, _) = page(answer);
        let found = messages.iter().find(|m| m.id == ids[1]).unwrap();
        assert_eq!(found.emoji_reactions, Some(vec![chip(FOX, &[1])]));
    }
}

#[test]
fn readers_hear_of_every_change_they_can_see_and_of_nothing_else() {
    let mut db = Store::memory();
    let chat = Channel::create(&mut db);
    db.add(2, &chat.group);
    db.act(2, link(4)).unwrap();
    let id = chat.say(&mut db, 1, "Friday");
    let post = chat.post("Fine");
    let everybody = [[1, 1], [2, 2], [2, 4]];
    for (n, command, changes) in [
        (2, post.clone(), true),
        (2, post, false),
        (2, chat.mark(&id), false),
        (2, chat.history(None), false),
        (2, chat.put(&id, FOX, true), true),
        (2, chat.put(&id, FOX, true), false),
        (2, chat.put(&id, TEA, false), false),
        (1, chat.react(&id, Reaction::Like, true), true),
        (1, chat.react(&id, Reaction::Like, true), false),
        (1, chat.react(&id, Reaction::Love, true), true),
        (1, chat.react(&id, Reaction::Love, false), true),
        (2, chat.put(&id, FOX, false), true),
        (1, chat.edit(&id, 0, "Friday"), false),
        (1, chat.edit(&id, 0, "Saturday"), true),
        (1, chat.edit(&id, 0, "Saturday"), false),
        (1, chat.delete(&id, 1), true),
        (1, chat.delete(&id, 1), false),
    ] {
        let expected = if changes { &everybody[..] } else { &[] };
        assert_eq!(chat.heard(&mut db, [n, n], command, &everybody), expected);
    }
}

#[test]
fn nobody_hears_of_hidden_people_and_of_their_messages() {
    let mut db = Store::memory();
    let chat = Channel::create(&mut db);
    for n in [2, 3] {
        db.add(n, &chat.group);
    }
    db.act(2, link(4)).unwrap();
    let open = chat.say(&mut db, 1, "from the owner");
    let own = chat.say(&mut db, 2, "from the second");
    let readers = [[1, 1], [3, 3]];
    for (revision, (blocker, target)) in [(3, 2), (2, 3)].into_iter().enumerate() {
        let code = identity(target);
        db.act(blocker, Block { code: code.clone() }).unwrap();
        // Hidden people act, and visible ones react to what they wrote.
        for (by, command) in [
            ([2, 2], chat.put(&open, FOX, true)),
            ([2, 4], chat.put(&open, FOX, false)),
            ([1, 1], chat.put(&own, FOX, true)),
            ([1, 1], chat.put(&own, FOX, false)),
            ([2, 4], chat.edit(&own, revision as u32, &code)),
            ([2, 2], chat.post("another one")),
        ] {
            assert_eq!(chat.heard(&mut db, by, command, &readers), [[1, 1]]);
        }
        db.act(blocker, Unblock { code }).unwrap();
    }
    // The reading device can be the one that somebody hides from.
    db.act(1, Block { code: identity(4) }).unwrap();
    let devices = [[2, 2], [2, 4]];
    let command = chat.put(&open, TEA, true);
    assert_eq!(chat.heard(&mut db, [1, 1], command, &devices), [[2, 2]]);
}

/// Another device can change what the hidden one wrote, and the other way
/// round. What counts is whether the reader's page changes.
#[test]
fn hiding_from_one_device_leaves_out_exactly_what_it_did() {
    let mut db = Store::memory();
    let chat = Channel::create(&mut db);
    for n in [2, 3] {
        db.add(n, &chat.group);
    }
    db.act(2, link(4)).unwrap();
    let open = chat.say(&mut db, 1, "from the owner");
    let own = chat.say(&mut db, 2, "from the second");
    db.act(3, Block { code: identity(4) }).unwrap();
    let (computer, hidden) = ([2, 2], [2, 4]);
    for (step, (by, command, changes)) in [
        (hidden, chat.put(&open, FOX, true), false),
        (computer, chat.put(&open, FOX, true), false),
        (computer, chat.put(&open, FOX, false), false),
        (computer, chat.put(&open, TEA, true), true),
        (hidden, chat.put(&open, TEA, false), true),
        // The old command takes one back and adds one.
        (hidden, chat.react(&open, Reaction::Like, true), false),
        (hidden, chat.react(&open, Reaction::Love, true), false),
        (computer, chat.react(&open, Reaction::Like, true), true),
        (hidden, chat.react(&open, Reaction::Love, true), true),
        // The message goes with an edit by the hidden device and comes back.
        (hidden, chat.edit(&own, 0, "one"), true),
        (hidden, chat.edit(&own, 1, "two"), false),
        (computer, chat.edit(&own, 2, "three"), true),
        (hidden, chat.delete(&own, 3), true),
        (hidden, chat.post("four"), false),
    ]
    .into_iter()
    .enumerate()
    {
        let before = db.act(3, chat.history(None)).unwrap();
        let heard = chat.heard(&mut db, by, command, &[[1, 1], [3, 3]]);
        assert_eq!(heard.contains(&[3, 3]), changes, "step {step}");
        let after = db.act(3, chat.history(None)).unwrap();
        assert_eq!(before != after, changes, "step {step}");
        assert_eq!(heard.contains(&[1, 1]), step != 1, "step {step}");
    }
}

#[test]
fn a_block_is_announced_to_nobody_but_the_person_who_set_it() {
    let mut db = Store::memory();
    let chat = Channel::create(&mut db);
    for n in [2, 3] {
        db.add(n, &chat.group);
    }
    db.act(2, link(4)).unwrap();
    // Everybody's page changes with the block, but only two may know why.
    let id = chat.say(&mut db, 2, "Friday");
    db.act(2, chat.put(&id, FOX, true)).unwrap();
    db.act(3, chat.put(&id, FOX, true)).unwrap();
    let code = identity(3);
    let readers = [[1, 1], [2, 2], [2, 4], [3, 3]];
    for command in [Block { code: code.clone() }, Unblock { code }] {
        let heard = chat.heard(&mut db, [2, 2], command.clone(), &readers);
        assert_eq!(heard, [[2, 2], [2, 4]]);
        assert!(chat.heard(&mut db, [2, 2], command, &readers).is_empty());
    }
}

#[test]
fn everybody_hears_when_somebody_goes_and_takes_their_reactions_along() {
    let mut db = Store::memory();
    let chat = Channel::create(&mut db);
    db.add(2, &chat.group);
    let id = chat.say(&mut db, 1, "Friday");
    let (group_id, code) = (chat.group.clone(), identity(3));
    let kick = Kick {
        group_id: group_id.clone(),
        code: code.clone(),
    };
    let ban = Ban {
        group_id: group_id.clone(),
        code,
    };
    for (n, command) in [(3, Leave { group_id }), (1, kick), (1, ban)] {
        db.add(3, &chat.group);
        db.act(3, chat.put(&id, FOX, true)).unwrap();
        let readers = [[1, 1], [2, 2]];
        assert_eq!(chat.heard(&mut db, [n, n], command, &readers), readers);
        assert_eq!(chat.chips(&mut db, 2, &id), []);
    }
}

#[test]
fn a_direct_conversation_has_reactions_and_its_archive_keeps_the_readers_own() {
    let mut db = Store::memory();
    let group = db.create();
    db.add(2, &group);
    let chat = direct::pair(&mut db, &group);
    let id = chat.say(&mut db, 2, "hello");
    for n in [1, 2] {
        db.act(n, chat.put(&id, FOX, true)).unwrap();
    }
    let end = EndDirect {
        id: chat.group.clone(),
    };
    db.act(2, end).unwrap();
    assert_eq!(db.groups(1).pop().unwrap().id, chat.group);
    assert_eq!(chat.chips(&mut db, 1, &id), [chip(FOX, &[1])]);
    for active in [true, false] {
        for n in [1, 2] {
            assert!(db.act(n, chat.put(&id, FOX, active)).is_err());
        }
    }
    assert_eq!(chat.chips(&mut db, 1, &id), [chip(FOX, &[1])]);
}

/// As schema 18 stored them: rowid, message, account, signing device and
/// choice, with the emoji it has to become. Changing a choice kept the rowid,
/// so the rowids are the order.
const OLD: [(i64, i64, u8, u8, &str, &str); 6] = [
    (3, 1, 3, 3, "love", HEART),
    (7, 2, 1, 1, "surprised", GASP),
    (9, 1, 1, 5, "like", THUMB),
    (12, 1, 2, 2, "love", HEART),
    (20, 2, 3, 3, "celebrate", PARTY),
    (21, 2, 2, 4, "laugh", LAUGH),
];

/// Three people with an ordinary, an edited and a deleted message.
fn write_v18(path: &Path) {
    let mut db = Connection::open(path).unwrap();
    db.execute_batch("PRAGMA foreign_keys=ON;").unwrap();
    let tx = db.transaction().unwrap();
    for migration in &MIGRATIONS[..18] {
        tx.execute_batch(migration).unwrap();
    }
    for n in 1..=3 {
        tx.execute(
            "INSERT INTO identities VALUES(?1,?2)",
            params![identity(n), [n; 32]],
        )
        .unwrap();
    }
    tx.execute(
        "INSERT INTO groups VALUES('group','Friends',?1)",
        [identity(1)],
    )
    .unwrap();
    for n in 1..=3 {
        tx.execute(
            "INSERT INTO members(group_id,code) VALUES('group',?1)",
            [identity(n)],
        )
        .unwrap();
    }
    tx.execute(
        "INSERT INTO channels VALUES('chat','group','general','text')",
        [],
    )
    .unwrap();
    for (sequence, author, signer, body, revision, editor) in [
        (1, 1, 1, "first", 0, None),
        (2, 2, 4, "second", 1, Some(2)),
        (3, 1, 1, "-", 1, None),
    ] {
        tx.execute(
            "INSERT INTO channel_messages(sequence,id,channel,author,signer,nonce,body,sent_at,revision,editor,deleted)
             VALUES(?1,?2,'chat',?3,?4,?2,?5,90,?6,?7,?5='-')",
            params![
                sequence,
                format!("{sequence:036}"),
                identity(author),
                identity(signer),
                body,
                revision,
                editor.map(identity)
            ],
        )
        .unwrap();
    }
    for (rowid, sequence, account, signer, choice, _) in OLD {
        tx.execute(
            "INSERT INTO reactions(rowid,sequence,group_id,account,signer,choice)
             VALUES(?1,?2,'group',?3,?4,?5)",
            params![rowid, sequence, identity(account), identity(signer), choice],
        )
        .unwrap();
    }
    tx.commit().unwrap();
}

fn old_chat() -> Channel {
    Channel {
        group: "group".into(),
        id: "chat".into(),
    }
}

/// Every reaction of either schema, by the column that says which one it is.
fn stored(db: &Connection, column: &str) -> Vec<(i64, i64, String, String, String)> {
    let query = format!(
        "SELECT rowid,sequence,account,signer,{column} FROM reactions
         WHERE group_id='group' ORDER BY rowid"
    );
    let row = |r: &rusqlite::Row<'_>| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?));
    rows(db, &query, [], row).unwrap()
}

fn check_converted(db: &mut Store) {
    let chat = old_chat();
    let (messages, _) = page(db.act(3, chat.history(None)).unwrap());
    let shown: Vec<_> = messages
        .into_iter()
        .map(|m| (m.body, m.revision, m.emoji_reactions.unwrap()))
        .collect();
    let first = vec![chip(HEART, &[3, 2]), chip(THUMB, &[1])];
    let second = vec![chip(GASP, &[1]), chip(PARTY, &[3]), chip(LAUGH, &[2])];
    assert_eq!(
        shown,
        [
            ("first".into(), Some(0), first),
            ("second".into(), Some(1), second),
        ]
    );
    let expected = OLD.map(|(id, sequence, account, signer, _, emoji)| {
        let signer = identity(signer);
        (id, sequence, identity(account), signer, emoji.to_owned())
    });
    assert_eq!(stored(&db.0, "emoji"), expected);
}

#[test]
fn a_v18_database_keeps_its_reactions_with_their_people_devices_and_order() {
    let path = std::env::temp_dir().join(format!("clarity-{}.sqlite", Uuid::new_v4()));
    write_v18(&path);
    let mut db = Store::open(&path).unwrap();
    check_converted(&mut db);
    drop(db);
    let mut db = Store::open(&path).unwrap();
    check_converted(&mut db);
    let chat = old_chat();
    let first = format!("{:036}", 1);
    db.act(2, chat.put(&first, THUMB, true)).unwrap();
    db.act(2, chat.put(&first, FOX, true)).unwrap();
    assert_eq!(
        chat.chips(&mut db, 1, &first),
        [chip(HEART, &[3, 2]), chip(THUMB, &[1, 2]), chip(FOX, &[2])]
    );
    db.act(1, chat.edit(&first, 0, "changed")).unwrap();
    assert_eq!(chat.chips(&mut db, 1, &first).len(), 3);
    drop(db);
    std::fs::remove_file(path).unwrap();
}

#[test]
fn a_failed_reaction_migration_leaves_v18_untouched_for_a_retry() {
    let path = std::env::temp_dir().join(format!("clarity-{}.sqlite", Uuid::new_v4()));
    write_v18(&path);
    let fixture = Connection::open(&path).unwrap();
    // A damaged row stops the copy, after the old table has moved aside.
    fixture
        .execute_batch(
            "PRAGMA ignore_check_constraints=ON;
             UPDATE reactions SET choice='wink' WHERE rowid=21;",
        )
        .unwrap();
    let everything = |db: &Connection| {
        let (version, schema) = (profiles::version(db), profiles::schema(db));
        (version, schema, stored(db, "choice"))
    };
    let before = everything(&fixture);
    assert_eq!((before.0, before.2.len()), (18, OLD.len()));
    for _ in 0..2 {
        assert!(Store::open(&path).is_err());
        assert_eq!(everything(&fixture), before);
    }
    fixture
        .execute_batch("UPDATE reactions SET choice='laugh' WHERE rowid=21;")
        .unwrap();
    drop(fixture);
    let mut db = Store::open(&path).unwrap();
    check_converted(&mut db);
    drop(db);
    std::fs::remove_file(path).unwrap();
}

#[test]
fn backups_from_before_and_after_the_migration_restore_with_their_reactions() {
    let dir = std::env::temp_dir().join(format!("clarity-{}", Uuid::new_v4()));
    std::fs::create_dir(&dir).unwrap();
    let live = dir.join("live.db");
    write_v18(&live);
    for version in [18, MIGRATIONS.len()] {
        let archive = dir.join("backup.db");
        let digest = backup(&live, &archive).unwrap();
        assert_eq!(verify_archive(&archive, &digest).unwrap(), digest);
        let restored = dir.join("restored.db");
        restore(&archive, &restored, &digest).unwrap();
        let found = Connection::open(&restored).unwrap();
        assert_eq!(profiles::version(&found), version);
        drop(found);
        check_converted(&mut Store::open(&restored).unwrap());
        std::fs::remove_file(archive).unwrap();
        std::fs::remove_file(restored).unwrap();
        check_converted(&mut Store::open(&live).unwrap());
    }
    std::fs::remove_file(live).unwrap();
    std::fs::remove_dir(dir).unwrap();
}

/// This is what a server from before the migration does with a new file.
#[test]
fn a_file_from_a_newer_server_is_refused_and_stays_as_it_is() {
    let path = std::env::temp_dir().join(format!("clarity-{}.sqlite", Uuid::new_v4()));
    drop(Store::open(&path).unwrap());
    let file = Connection::open(&path).unwrap();
    let next = MIGRATIONS.len() + 1;
    file.execute_batch(&format!("PRAGMA user_version={next}"))
        .unwrap();
    let schema = profiles::schema(&file);
    let refusal = Store::open(&path).err().unwrap().to_string();
    assert_eq!(refusal, "unsupported groups database version");
    assert_eq!(
        (profiles::version(&file), profiles::schema(&file)),
        (next, schema)
    );
    drop(file);
    std::fs::remove_file(path).unwrap();
}
