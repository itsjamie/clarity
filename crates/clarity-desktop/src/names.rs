//! What to call a person. Every screen that shows someone asks [`Names`], so
//! one person has the same name everywhere.
use clarity_identity::Contacts;
use clarity_protocol::{DirectState, GroupSnapshot, SharedName, code};
use std::borrow::Cow;

/// Stands in for someone who wrote in a group and has since left it.
const FORMER_MEMBER: &str = "Former member";

/// Your contact name for someone, then the name they share with their groups
/// and their friends, then their friend code. A blank name counts as missing.
/// So does a contact name that only repeats the code, which is what adding a
/// friend without a nickname stores.
///
/// A shared name is chosen by its owner, and two people can choose the same
/// one. Where someone decides whether to trust a person, such as a message or
/// a friend request, show the friend code as well.
#[derive(Clone, Copy)]
pub struct Names<'a> {
    contacts: &'a Contacts,
    groups: &'a [GroupSnapshot],
    listed: &'a [SharedName],
    you: Option<(&'a str, &'a str)>,
}

/// Who wrote a message.
#[derive(Debug, PartialEq, Eq)]
pub struct Author<'a> {
    pub name: &'a str,
    /// They left the group. The name says nothing about who they were unless
    /// they are a contact, so offer the code, for example on hover.
    pub former: bool,
}

impl<'a> Names<'a> {
    /// `groups` is the last confirmed roster, or the part of it at hand.
    pub fn new(contacts: &'a Contacts, groups: &'a [GroupSnapshot]) -> Self {
        Self {
            contacts,
            groups,
            listed: &[],
            you: None,
        }
    }

    /// Adds names that arrive outside the roster, such as with the block list
    /// or with friend requests.
    pub fn with_listed(self, listed: &'a [SharedName]) -> Self {
        Self { listed, ..self }
    }

    /// Names this account from `display_name` until the server has a name for it.
    pub fn with_you(self, code: &'a str, display_name: &'a str) -> Self {
        Self {
            you: Some((code, display_name)),
            ..self
        }
    }

    pub fn of(&self, code: &'a str) -> &'a str {
        self.known(code).unwrap_or(code)
    }

    /// The name alone, for a place that shows the code beside it.
    pub fn known(&self, code: &str) -> Option<&'a str> {
        self.contact(code)
            .or_else(|| self.shared(code))
            .or_else(|| self.friend(code))
            .or_else(|| self.kept(code))
            .or_else(|| {
                let (you, name) = self.you?;
                (you == code).then_some(name).and_then(present)
            })
    }

    /// This person is in your contacts, with a nickname or without.
    pub fn is_contact(&self, code: &str) -> bool {
        self.contacts.name_of(code).is_some()
    }

    /// A pending invitation can supply a nickname but does not establish friendship.
    pub fn is_confirmed_friend(&self, code: &str) -> bool {
        self.contacts.active().any(|contact| contact.code == code)
    }

    pub fn author(&self, group: &GroupSnapshot, code: &'a str) -> Author<'a> {
        let here = self.is_in(group, code);
        Author {
            name: if here {
                self.of(code)
            } else {
                self.contact(code)
                    .or_else(|| self.friend(code))
                    .unwrap_or(FORMER_MEMBER)
            },
            former: !here,
        }
    }

    /// The text of a message with "@Mara" where it says "@clr-…". Codes of people who are not in
    /// the group stay, unless they are contacts. So does everything that is no mention.
    pub fn mentions<'t>(&self, group: &GroupSnapshot, text: &'t str) -> Cow<'t, str> {
        let mut shown = Cow::Borrowed(text);
        // The last one first, or the places of the others would move.
        for (place, code) in code::mentions(text).collect::<Vec<_>>().into_iter().rev() {
            if let Some(name) = self.mentioned(group, &code) {
                shown.to_mut().replace_range(place, &format!("@{name}"));
            }
        }
        shown
    }

    /// The name to show for the code in a mention. None leaves the code there.
    pub fn mentioned(&self, group: &GroupSnapshot, code: &str) -> Option<&'a str> {
        match self.is_in(group, code) {
            true => self.known(code),
            false => self.contact(code).or_else(|| self.friend(code)),
        }
    }

    fn is_in(&self, group: &GroupSnapshot, code: &str) -> bool {
        group.direct.is_some()
            || self.you.is_some_and(|(you, _)| you == code)
            || group.members.iter().any(|member| member.code == code)
    }

    fn contact(&self, code: &str) -> Option<&'a str> {
        let name = present(self.contacts.name_of(code)?)?;
        (clarity_protocol::code::normalize(name).as_deref() != Some(code)).then_some(name)
    }

    /// What a friend calls themselves, saved from the last time they were seen.
    fn friend(&self, code: &str) -> Option<&'a str> {
        present(self.contacts.shared_name_of(code)?)
    }

    /// The name in use now, which every group and conversation repeats.
    fn shared(&self, code: &str) -> Option<&'a str> {
        let members = self.groups.iter().flat_map(|group| &group.members);
        members
            .filter(|member| member.code == code)
            .filter_map(|member| member.name.as_deref())
            .chain(self.peers(code, false))
            .find_map(present)
    }

    /// The name someone had when they were banned or blocked, or when a
    /// conversation ended. They may use another one by now.
    fn kept(&self, code: &str) -> Option<&'a str> {
        let bans = self
            .groups
            .iter()
            .filter_map(|group| group.ban_names.as_ref());
        let listed = bans.flatten().chain(self.listed);
        self.peers(code, true)
            .chain(
                listed
                    .filter(|known| known.code == code)
                    .map(|known| known.name.as_str()),
            )
            .find_map(present)
    }

    fn peers(&self, code: &str, ended: bool) -> impl Iterator<Item = &'a str> {
        let directs = self.groups.iter().filter_map(|group| group.direct.as_ref());
        directs
            .filter(move |direct| {
                direct.peer == code && (direct.state == DirectState::Archived) == ended
            })
            .filter_map(|direct| direct.name.as_deref())
    }
}

/// "Mara, Dan and Priya", for a sentence.
pub fn list(names: &[&str]) -> String {
    match names {
        [] => String::new(),
        [one] => (*one).to_owned(),
        [first @ .., last] => format!("{} and {last}", first.join(", ")),
    }
}

fn present(name: &str) -> Option<&str> {
    let name = name.trim();
    (!name.is_empty()).then_some(name)
}

#[cfg(test)]
mod tests {
    use super::*;
    use clarity_protocol::{DirectConversation, GroupMember, GroupRole};

    #[test]
    fn a_list_of_names_reads_like_a_sentence() {
        assert_eq!(list(&[]), "");
        assert_eq!(list(&["Mara"]), "Mara");
        assert_eq!(list(&["Mara", "Dan"]), "Mara and Dan");
        assert_eq!(list(&["Mara", "Dan", "Priya"]), "Mara, Dan and Priya");
    }

    const MARA: &str = "clr-MARA-MARA";
    const DAN: &str = "clr-DANI-DANI";
    const ME: &str = "clr-MEME-MEME";

    fn contacts(entries: &[(&str, &str)]) -> Contacts {
        let mut contacts = Contacts::default();
        for (code, name) in entries {
            contacts.add(code, name, ME).unwrap();
        }
        contacts
    }

    fn group(id: &str, members: &[(&str, Option<&str>)]) -> GroupSnapshot {
        GroupSnapshot {
            id: id.into(),
            name: "Friends".into(),
            direct: None,
            voice_enabled: None,
            media: None,
            show_presence: false,
            show_voice: None,
            channels: vec![],
            members: members
                .iter()
                .map(|(code, name)| GroupMember {
                    code: (*code).into(),
                    name: name.map(Into::into),
                    role: GroupRole::Member,
                    blocked: false,
                    online: false,
                    voice_channel_id: None,
                })
                .collect(),
            bans: vec![],
            ban_names: None,
            invites: vec![],
            gifs: None,
        }
    }

    fn direct(peer: &str, name: Option<&str>, state: DirectState) -> GroupSnapshot {
        GroupSnapshot {
            direct: Some(DirectConversation {
                peer: peer.into(),
                name: name.map(Into::into),
                ended_at: (state == DirectState::Archived).then_some(1),
                state,
            }),
            ..group("dm", &[])
        }
    }

    fn listed(code: &str, name: &str) -> SharedName {
        SharedName {
            code: code.into(),
            name: name.into(),
        }
    }

    #[test]
    fn your_name_for_someone_wins_then_theirs_then_the_code() {
        let friend = contacts(&[(MARA, "Mara K")]);
        let nobody = Contacts::default();
        let groups = [group("g", &[(MARA, Some("Captain")), (DAN, Some(""))])];
        assert_eq!(Names::new(&friend, &groups).of(MARA), "Mara K");
        assert_eq!(Names::new(&nobody, &groups).of(MARA), "Captain");
        assert_eq!(Names::new(&nobody, &groups).of(DAN), DAN);
        assert_eq!(Names::new(&nobody, &groups).known(DAN), None);
        assert_eq!(Names::new(&nobody, &[]).of(MARA), MARA);
        // An older server sends no names at all.
        let old = [group("g", &[(MARA, None)])];
        assert_eq!(Names::new(&nobody, &old).of(MARA), MARA);
    }

    #[test]
    fn a_blank_contact_name_never_hides_the_person() {
        let groups = [group("g", &[(MARA, Some("Captain")), (DAN, Some(" "))])];
        for blank in ["", "   ", "\u{a0}\t"] {
            let contacts = contacts(&[(MARA, blank), (DAN, blank)]);
            let names = Names::new(&contacts, &groups);
            assert_eq!(names.of(MARA), "Captain");
            assert_eq!(names.of(DAN), DAN);
        }
    }

    #[test]
    fn a_friend_added_without_a_nickname_shows_the_name_they_share() {
        // The Friends screen stores the code as it was typed.
        for typed in [MARA, "clr-mara-mara", "MARA MARA"] {
            let contacts = contacts(&[(MARA, typed)]);
            let groups = [group("g", &[(MARA, Some("Captain"))])];
            assert_eq!(Names::new(&contacts, &groups).of(MARA), "Captain");
            assert_eq!(Names::new(&contacts, &[]).of(MARA), MARA);
        }
        let contacts = contacts(&[(MARA, "Jonathan")]);
        assert_eq!(Names::new(&contacts, &[]).of(MARA), "Jonathan");
    }

    #[test]
    fn a_friend_outside_your_groups_goes_by_the_name_they_chose() {
        let mut contacts = contacts(&[(MARA, MARA), (DAN, "Dan")]);
        contacts.learn_name(MARA, "Captain");
        contacts.learn_name(DAN, "Daniel");
        let names = Names::new(&contacts, &[]);
        assert_eq!(names.of(MARA), "Captain");
        assert_eq!(names.of(DAN), "Dan", "your name for them wins");
        // Who left a group is still your friend.
        let left = [group("g", &[(ME, None)])];
        let author = Names::new(&contacts, &left).author(&left[0], MARA);
        assert_eq!((author.name, author.former), ("Captain", true));
        let text = Names::new(&contacts, &left).mentions(&left[0], "@clr-MARA-MARA");
        assert_eq!(text, "@Captain");
        // A group hears of a new name while a friend may be away.
        let groups = [group("g", &[(MARA, Some("Commodore"))])];
        assert_eq!(Names::new(&contacts, &groups).of(MARA), "Commodore");
    }

    #[test]
    fn a_direct_message_names_its_peer_before_and_after_it_ends() {
        let nobody = Contacts::default();
        for state in [
            DirectState::Incoming,
            DirectState::Outgoing,
            DirectState::Active,
            DirectState::Archived,
        ] {
            let groups = [direct(MARA, Some("Captain"), state)];
            assert_eq!(Names::new(&nobody, &groups).of(MARA), "Captain");
        }
    }

    #[test]
    fn a_name_in_use_now_wins_over_one_kept_from_before() {
        let nobody = Contacts::default();
        let archive = direct(MARA, Some("Old name"), DirectState::Archived);
        let mut banned = group("b", &[]);
        banned.ban_names = Some(vec![listed(MARA, "Older name")]);
        let blocks = [listed(MARA, "Oldest name")];
        let now = group("g", &[(MARA, Some("Captain"))]);
        let groups = [archive, banned, now];
        let names = |groups| Names::new(&nobody, groups).with_listed(&blocks);
        assert_eq!(names(&groups[..]).of(MARA), "Captain");
        assert_eq!(names(&groups[..2]).of(MARA), "Old name");
        assert_eq!(names(&groups[1..2]).of(MARA), "Older name");
        assert_eq!(names(&[]).of(MARA), "Oldest name");
        assert_eq!(names(&[]).of(DAN), DAN);
    }

    #[test]
    fn your_own_name_is_the_one_others_see() {
        let nobody = Contacts::default();
        let named = [group("g", &[(ME, Some("Jamie"))])];
        let unnamed = [group("g", &[(ME, Some(""))])];
        let you = |groups| Names::new(&nobody, groups).with_you(ME, " Jamie S ");
        assert_eq!(you(&named[..]).of(ME), "Jamie");
        assert_eq!(you(&unnamed[..]).of(ME), "Jamie S");
        assert_eq!(you(&unnamed[..]).of(MARA), MARA);
        assert_eq!(Names::new(&nobody, &[]).with_you(ME, " ").of(ME), ME);
    }

    #[test]
    fn someone_who_left_is_a_former_member_unless_they_are_a_contact() {
        let contacts = contacts(&[(MARA, "Mara K"), (DAN, "")]);
        // Their name in another group says nothing about this one.
        let groups = [group("g", &[(ME, None)]), group("h", &[(DAN, Some("Dan"))])];
        let names = Names::new(&contacts, &groups).with_you(ME, "Jamie");
        let author = |name, former| Author { name, former };
        assert_eq!(names.author(&groups[0], MARA), author("Mara K", true));
        assert_eq!(names.author(&groups[0], DAN), author("Former member", true));
        assert_eq!(names.author(&groups[1], DAN), author("Dan", false));
        assert_eq!(names.author(&groups[0], ME), author("Jamie", false));
    }

    #[test]
    fn a_message_says_who_it_mentions() {
        let contacts = contacts(&[(MARA, "Mara K")]);
        let groups = [
            group("g", &[(DAN, Some("Dan")), (ME, None)]),
            group("h", &[(MARA, Some("Captain")), (DAN, Some("Dan"))]),
        ];
        let names = Names::new(&contacts, &groups).with_you(ME, "Jamie");
        let shown = |group: &GroupSnapshot, text| names.mentions(group, text).into_owned();
        assert_eq!(
            shown(
                &groups[0],
                "@clr-MEME-MEME, ask @clr-dani-dani. ❤ @clr-DANI-DANI"
            ),
            "@Jamie, ask @Dan. ❤ @Dan"
        );
        // Mara left this group, and is a contact. Nobody else knows who that was.
        assert_eq!(shown(&groups[0], "@clr-MARA-MARA?"), "@Mara K?");
        let nobody = Contacts::default();
        let unknown = Names::new(&nobody, &groups).mentions(&groups[0], "@clr-MARA-MARA?");
        assert_eq!(unknown, "@clr-MARA-MARA?");
        for typed in ["", "@everyone", "me@clr-DANI-DANI", "@clr-DANI-DANIE"] {
            assert!(
                matches!(names.mentions(&groups[0], typed), Cow::Borrowed(same) if same == typed)
            );
        }
        let private = [direct(DAN, Some("Dan"), DirectState::Active)];
        let names = Names::new(&nobody, &private).with_you(ME, "Jamie");
        assert_eq!(names.mentions(&private[0], "@clr-DANI-DANI"), "@Dan");
    }

    #[test]
    fn both_people_in_a_direct_message_keep_their_names() {
        let nobody = Contacts::default();
        for state in [DirectState::Active, DirectState::Archived] {
            // A direct message has no member list.
            let groups = [direct(MARA, Some("Captain"), state)];
            let names = Names::new(&nobody, &groups).with_you(ME, "Jamie");
            for (code, name) in [(MARA, "Captain"), (ME, "Jamie")] {
                let author = names.author(&groups[0], code);
                assert_eq!((author.name, author.former), (name, false));
            }
        }
    }
}
