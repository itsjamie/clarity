//! Questions before something that can't be undone. Every page asks through
//! [`Groups::ask_first`], and one sheet over the app does the rest.
use super::{
    Field, Focus, Groups, Place, Roster, Task,
    devices::{Device, friend_code},
    explanation,
};
use crate::{dates, names::Names, theme::Palette, ui};
use clarity_identity::Store;
use clarity_protocol::{ChannelKind, GroupCommand, GroupError, GroupRole};

/// One question at a time.
///
/// ```text
/// None   --a page asks-->        Open
/// Open   --cancelled-->          None
/// Open   --confirmed-->          Sent    the command goes out
/// Sent   --accepted-->           None
/// Sent   --confirmed again-->    Sent    only after a failure, which the sheet explains
/// Sent   --what was typed is wrong-->  None    the page says so at its field
/// Sent   --cancelled-->          None    the command may still succeed
/// any    --the page behind it is gone-->  None
/// any    --server, identity or account--> None
/// ```
///
/// The page behind it is its place and the ticket of its private content. A
/// question about something the server took away must not stay open. No
/// terminal state.
#[derive(Default)]
pub(super) enum Question {
    #[default]
    None,
    Open(GroupCommand, Page),
    Sent(GroupCommand, Page),
}

#[derive(Clone, PartialEq, Eq)]
pub(super) struct Page {
    place: Option<Place>,
    ticket: u64,
}

impl Question {
    /// Checks the page and how the command does. True when it goes away
    /// because of what was typed on the page, to correct it there.
    fn reconcile(&mut self, page: &Page, task: impl Fn(&GroupCommand) -> Task) -> bool {
        let (over, typed) = match self {
            Self::None => return false,
            Self::Open(_, asked) => (asked != page, false),
            Self::Sent(_, asked) if asked != page => (true, false),
            Self::Sent(command, _) => match task(command) {
                Task::Idle => (true, false),
                Task::Running => (false, false),
                Task::Failed(error) => {
                    let typed = wrong_entry(command, error).is_some();
                    (typed, typed)
                }
            },
        };
        if over {
            *self = Self::None;
        }
        typed
    }

    /// The command to send, if the question allows one now.
    fn confirm(&mut self, task: Task) -> Option<GroupCommand> {
        match std::mem::take(self) {
            Self::Open(command, page) => {
                *self = Self::Sent(command.clone(), page);
                Some(command)
            }
            Self::Sent(command, page) => {
                *self = Self::Sent(command.clone(), page);
                matches!(task, Task::Failed(_)).then_some(command)
            }
            Self::None => None,
        }
    }

    fn command(&self) -> Option<&GroupCommand> {
        match self {
            Self::None => None,
            Self::Open(command, _) | Self::Sent(command, _) => Some(command),
        }
    }
}

/// The question in words. `confirm` repeats the verb of the title.
struct Words {
    title: String,
    body: String,
    confirm: String,
    danger: bool,
}

/// `devices` are the ones on the page behind the question. `in_call` says that
/// the user's own call ends with it.
fn words(
    command: &GroupCommand,
    roster: &Roster,
    names: Names,
    devices: &[Device],
    in_call: bool,
) -> Option<Words> {
    use GroupCommand as C;
    let group = |id: &str| {
        roster
            .group(id)
            .map_or("this group", |g| g.name.as_str())
            .to_owned()
    };
    let peer = |id: &str| {
        let direct = roster.group(id).and_then(|g| g.direct.as_ref());
        direct
            .map_or("this person", |d| names.of(&d.peer))
            .to_owned()
    };
    let (title, body, confirm, danger) = match command {
        C::Leave { group_id } => (
            format!("Leave {}?", group(group_id)),
            match in_call {
                true => "You also leave its call. You need a new invitation to come back.".into(),
                false => "You need a new invitation to come back.".into(),
            },
            "Leave group".into(),
            true,
        ),
        C::Delete { group_id } => (
            format!("Delete {}?", group(group_id)),
            format!(
                "{}Everyone loses its channels and messages. This can't be undone.",
                if in_call { "Your call ends. " } else { "" }
            ),
            "Delete group".into(),
            true,
        ),
        C::DeleteChannel {
            group_id,
            channel_id,
        } => {
            let channels = roster.group(group_id).map(|g| &g.channels);
            let channel = channels.and_then(|all| all.iter().find(|c| c.id == *channel_id));
            let name = channel.map_or("this channel", |c| c.name.as_str());
            match channel.map(|c| c.kind) {
                Some(ChannelKind::Voice) => (
                    format!("Delete {name}?"),
                    "A call in it ends for everyone. This can't be undone.".into(),
                    "Delete channel".into(),
                    true,
                ),
                _ => (
                    format!("Delete #{name}?"),
                    "Everyone loses its messages. This can't be undone.".into(),
                    "Delete channel".into(),
                    true,
                ),
            }
        }
        C::Kick { group_id, code } => (
            format!("Remove {}?", names.of(code)),
            format!(
                "They need a new invitation to come back to {}.",
                group(group_id)
            ),
            format!("Remove {}", names.of(code)),
            true,
        ),
        C::Ban { group_id, code } => (
            format!("Ban {}?", names.of(code)),
            format!(
                "They lose access to {} and can't come back, even with an invitation.",
                group(group_id)
            ),
            format!("Ban {}", names.of(code)),
            true,
        ),
        C::SetRole {
            role: GroupRole::Moderator,
            code,
            ..
        } => (
            format!("Make {} a moderator?", names.of(code)),
            "Moderators invite, remove and ban people, and change channels.".into(),
            "Make moderator".into(),
            false,
        ),
        C::SetRole { code, .. } => (
            format!("Remove {} as moderator?", names.of(code)),
            "They stay in the group as a member. Invitations they made stop working.".into(),
            "Remove moderator".into(),
            true,
        ),
        C::Transfer { group_id, code } => (
            format!("Give {} to {}?", group(group_id), names.of(code)),
            "They become the owner and you become a member. Invitations you made stop working. \
             Only they can undo it."
                .into(),
            "Give ownership".into(),
            true,
        ),
        C::RevokeInvite {
            group_id,
            invite_id,
        } => {
            let open = roster.group(group_id).map(|g| g.invites.iter());
            let invite = open.and_then(|mut all| all.find(|i| i.id == *invite_id));
            let until = invite.and_then(|i| dates::moment(i.expires_at));
            let which = until.map(|ends| format!("It works until {ends}. "));
            (
                "Revoke this invitation?".into(),
                format!(
                    "{}Once revoked, its link lets nobody in.",
                    which.unwrap_or_default()
                ),
                "Revoke invitation".into(),
                true,
            )
        }
        C::Block { code } => (
            format!("Block {}?", names.of(code)),
            format!(
                "You and {} no longer see each other's direct messages, online status, friend \
                 requests and room updates. If you are in a call together, it ends for both of \
                 you. Groups you share and guest links stay as they are.",
                names.of(code)
            ),
            "Block".into(),
            true,
        ),
        C::Unblock { code } => (
            format!("Unblock {}?", names.of(code)),
            "They can message you and see when you are online again.".into(),
            "Unblock".into(),
            false,
        ),
        C::EndDirect { id } => (
            format!("End your messages with {}?", peer(id)),
            "You lose access. They keep a copy they can only read.".into(),
            "End conversation".into(),
            true,
        ),
        C::EraseArchive { id } => (
            format!("Erase your messages with {}?", peer(id)),
            "This removes what is left of them from the server. This can't be undone.".into(),
            "Erase messages".into(),
            true,
        ),
        C::RevokeDevice { public_key } => {
            let (name, code) = (
                Device::name_of(devices, public_key),
                friend_code(public_key),
            );
            // Several devices can have the same name.
            let which = match name == code {
                true => String::new(),
                false => format!("Its friend code is {code}. "),
            };
            (
                format!("Remove {name}?"),
                format!("{which}It loses access to your groups and direct messages at once."),
                "Remove device".into(),
                true,
            )
        }
        C::IssueRecovery => (
            "Make a new recovery code?".into(),
            "A code you saved before stops working at once.".into(),
            "Make new code".into(),
            false,
        ),
        C::Recover { .. } => (
            "Recover this account?".into(),
            "This device takes over the account. Its linked devices lose access, and \
             invitations it sent stop working."
                .into(),
            "Recover account".into(),
            true,
        ),
        // The rest can be undone, or says enough by itself.
        _ => return None,
    };
    Some(Words {
        title,
        body,
        confirm,
        danger,
    })
}

/// What is wrong with something the user typed, when that is why the server
/// said no. The page says it at the field.
pub(super) fn wrong_entry(command: &GroupCommand, error: GroupError) -> Option<&'static str> {
    match (command, error) {
        // It never says more, so that nobody can try codes out.
        (GroupCommand::Recover { .. }, GroupError::Forbidden) => {
            Some("This code doesn't work. Only the newest one does, and only once.")
        }
        _ => None,
    }
}

impl Groups {
    fn question_page(&self) -> Page {
        Page {
            place: self.places.get().cloned(),
            ticket: self.private.ticket(),
        }
    }

    /// Sends `command` once the user has confirmed it in a sheet.
    pub(super) fn ask_first(&mut self, command: GroupCommand) {
        self.dismiss_failure();
        self.question = Question::Open(command, self.question_page());
    }

    pub(super) fn question_sheet(&mut self, ctx: &egui::Context, pal: &Palette, store: &Store) {
        let page = self.question_page();
        let requests = &self.requests;
        let wrong = self
            .question
            .reconcile(&page, |command| requests.task(|c| c == command));
        if wrong {
            self.forms.focus = Focus::Into(Field::Recovery);
        }
        let Some(command) = self.question.command() else {
            return;
        };
        let task = self.task(|c| c == command);
        let roster = self.roster();
        let in_call = self.ends_call(command);
        let (names, devices) = (roster.names(store), self.private.devices());
        let Some(words) = words(command, &roster, names, devices, in_call) else {
            // Nothing to ask about after all.
            if let Some(command) = self.question.confirm(task) {
                self.issue(command);
            }
            return;
        };
        let mut sheet =
            ui::Confirm::new("group question", &words.title, &words.body, &words.confirm);
        if words.danger {
            sheet = sheet.danger();
        }
        let error = task.error().map(explanation);
        match sheet.busy(task.running()).error(error).show(ctx, pal) {
            Some(ui::Choice::Confirm) => {
                if let Some(command) = self.question.confirm(task) {
                    self.issue(command);
                }
            }
            Some(ui::Choice::Cancel) => {
                self.question = Question::None;
                self.dismiss_failure();
            }
            None => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::groups::channel_notifications::tests::group as crew;
    use clarity_identity::Contacts;

    fn page(ticket: u64) -> Page {
        Page {
            place: Some(Place::Add),
            ticket,
        }
    }

    fn leave() -> GroupCommand {
        GroupCommand::Leave {
            group_id: "g".into(),
        }
    }

    #[test]
    fn a_confirmed_question_stays_until_the_server_answers() {
        let mut question = Question::Open(leave(), page(1));
        question.reconcile(&page(1), |_| Task::Idle);
        assert_eq!(question.confirm(Task::Idle), Some(leave()));
        question.reconcile(&page(1), |_| Task::Running);
        // A second click sends nothing.
        assert_eq!(question.confirm(Task::Running), None);
        let failed = Task::Failed(GroupError::Unavailable);
        question.reconcile(&page(1), |_| failed);
        assert_eq!(question.confirm(failed), Some(leave()));
        question.reconcile(&page(1), |_| Task::Idle);
        assert!(question.command().is_none());
    }

    #[test]
    fn a_question_goes_with_the_page_that_asked() {
        for mut question in [
            Question::Open(leave(), page(1)),
            Question::Sent(leave(), page(1)),
        ] {
            question.reconcile(&page(2), |_| Task::Running);
            assert!(question.command().is_none());
            assert_eq!(question.confirm(Task::Idle), None);
        }
    }

    #[test]
    fn every_question_names_what_it_is_about_and_repeats_the_verb() {
        let mut contacts = Contacts::default();
        let code = "clr-MARA-MARA";
        contacts.add(code, "Mara", "clr-MEME-MEME").unwrap();
        let roster = Roster {
            groups: vec![crew()].into(),
            me: "me".into(),
        };
        let names = Names::new(&contacts, &roster);
        let (group_id, code) = (crew().id, code.to_owned());
        let commands = [
            (leave(), crew().name),
            (
                GroupCommand::DeleteChannel {
                    group_id: group_id.clone(),
                    channel_id: crew().channels[0].id.clone(),
                },
                crew().channels[0].name.clone(),
            ),
            (
                GroupCommand::Kick {
                    group_id: group_id.clone(),
                    code: code.clone(),
                },
                "Mara".into(),
            ),
            (GroupCommand::Ban { group_id, code }, "Mara".into()),
        ];
        for (command, about) in commands {
            let words = words(&command, &roster, names, &[], false).unwrap();
            assert!(words.title.contains(&about), "{}", words.title);
            let verb = words.title.split(' ').next().unwrap();
            assert!(words.confirm.starts_with(verb), "{}", words.confirm);
            assert!(words.danger);
        }
        assert!(super::words(&GroupCommand::List, &roster, names, &[], false).is_none());
    }

    #[test]
    fn a_question_that_ends_the_own_call_says_so() {
        let (contacts, roster) = (Contacts::default(), Roster::default());
        let names = Names::new(&contacts, &roster);
        let group_id = || "g".to_owned();
        for command in [
            GroupCommand::Leave {
                group_id: group_id(),
            },
            GroupCommand::Delete {
                group_id: group_id(),
            },
        ] {
            let body = |in_call| words(&command, &roster, names, &[], in_call).unwrap().body;
            assert!(!body(false).contains("call"), "{}", body(false));
            assert!(body(true).contains("call"), "{}", body(true));
            // The rest stays the same.
            assert!(body(true).ends_with(&body(false)));
        }
    }

    #[test]
    fn a_question_about_a_device_tells_it_from_others_with_the_same_name() {
        let key = |n: u8| clarity_client::presence::group_creator_key([n; 32]);
        let named = |n| clarity_protocol::DeviceName {
            public_key: key(n),
            name: "Windows computer".into(),
        };
        let devices = Device::list(vec![key(6), key(7), key(8)], Some(vec![named(6), named(7)]));
        let (contacts, roster) = (Contacts::default(), Roster::default());
        let names = Names::new(&contacts, &roster);
        // The last one was removed elsewhere while the question was open.
        for (n, name) in [
            (6, Some("Windows computer")),
            (7, Some("Windows computer")),
            (8, None),
            (9, None),
        ] {
            let command = GroupCommand::RevokeDevice { public_key: key(n) };
            let words = words(&command, &roster, names, &devices, false).unwrap();
            let code = clarity_protocol::code::encode(&[n; 32]);
            assert_eq!(words.title, format!("Remove {}?", name.unwrap_or(&code)));
            let which = format!("Its friend code is {code}. ");
            assert_eq!(words.body.starts_with(&which), name.is_some());
            assert!(words.danger);
        }
    }

    #[test]
    fn a_question_makes_room_for_what_was_typed_wrong() {
        let recover = || GroupCommand::Recover {
            token: "wrong".into(),
        };
        let forbidden = Task::Failed(GroupError::Forbidden);
        let mut question = Question::Open(recover(), page(1));
        assert_eq!(question.confirm(Task::Idle), Some(recover()));
        assert!(!question.reconcile(&page(1), |_| Task::Running));
        // The server never decided, so the same code may still work.
        let lost = Task::Failed(GroupError::Unavailable);
        assert!(!question.reconcile(&page(1), |_| lost));
        assert_eq!(question.confirm(lost), Some(recover()));
        assert!(question.reconcile(&page(1), |_| forbidden));
        assert!(question.command().is_none());
        // Nothing to correct on another page, or for another command.
        let mut question = Question::Sent(recover(), page(1));
        assert!(!question.reconcile(&page(2), |_| forbidden));
        assert!(question.command().is_none());
        let mut question = Question::Sent(leave(), page(1));
        assert!(!question.reconcile(&page(1), |_| forbidden));
        assert_eq!(question.command(), Some(&leave()), "the sheet explains it");
        // It is no missing permission.
        let general = explanation(GroupError::Forbidden);
        let wrong = wrong_entry(&recover(), GroupError::Forbidden);
        assert!(wrong.is_some_and(|why| why != general));
    }

    #[test]
    fn revoking_says_until_when_the_invitation_would_work() {
        let mut group = crew();
        group.invites = vec![clarity_protocol::GroupInvite {
            id: "invite".into(),
            expires_at: 1_700_000_000,
        }];
        let contacts = Contacts::default();
        let revoke = |id: &str| GroupCommand::RevokeInvite {
            group_id: group.id.clone(),
            invite_id: id.into(),
        };
        let roster = Roster {
            groups: vec![group.clone()].into(),
            me: "me".into(),
        };
        let names = Names::new(&contacts, &roster);
        let words = |id| words(&revoke(id), &roster, names, &[], false).unwrap();
        let ends = dates::moment(1_700_000_000).unwrap();
        let one = words("invite");
        assert!(one.body.starts_with(&format!("It works until {ends}. ")));
        assert!(one.danger && one.confirm.starts_with("Revoke"));
        // It ran out or was used while the sheet opened.
        assert!(words("gone").body.starts_with("Once revoked"));
    }
}
