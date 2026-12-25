//! This device takes the code of another one, to use its groups. A link asks
//! first, in a sheet over the app. Whoever types the code does so in the
//! settings.
use super::{
    Connection, Drive, Groups, Intent,
    account::Account,
    devices::{NO_LINKS, STAYING, SWITCHING},
    direct, explanation, group_config,
    private::Content,
};
use crate::{
    icons::Icon,
    pasted::Pasted,
    state::device_name,
    theme::Palette,
    ui::{Button, Choice, Confirm, Field, SettingsGroup, SettingsRow, submitted},
};
use clarity_client::presence::{Redeemed, redeem_device_link};
use clarity_protocol::{GroupError, links::AppLink};
use egui::Ui;
use tokio::sync::oneshot::{Receiver, Sender, channel, error::TryRecvError};

/// One use of a code, and where it began. That is also where people read how
/// it goes. It lets this device in, so it is not `Debug`.
#[derive(Clone, PartialEq, Eq)]
pub(super) struct Attempt {
    code: String,
    /// A link brought the code. Otherwise somebody typed it in the settings.
    by_link: bool,
}

/// How this device gets to the groups of another one.
///
/// ```text
/// Idle | Failed  --a link brings a code-->               Offered   a sheet asks
/// Offered | Failed  --"Link this device" in the sheet--> Wanted
/// Idle | Failed  --the same in the settings-->           Wanted
/// Idle | Failed  --the same, but that is no code-->      Failed
/// Wanted  --a frame while the app is online-->           Asked
/// Asked   --the server links it-->    Idle    the groups of that device replace the ones here
/// Asked   --refused | no answer-->    Failed
/// Offered | Failed  --the sheet closes-->                Idle
/// Failed  --the typed text changes | its page closes-->  Idle
/// any     --server, identity or account-->               Idle      the whole owner is replaced
/// ```
///
/// Asked owns the answer it waits for, so a late one dies with it. Closing a
/// page leaves it alone, because the server may have linked this device by
/// then, and nothing else starts meanwhile. A code works again for the device
/// that used it, so trying once more does no harm. No terminal state.
#[derive(Default)]
pub(super) enum Linking {
    #[default]
    Idle,
    Offered(String),
    Wanted(Attempt),
    Asked(Attempt, Receiver<Redeemed>),
    Failed(Attempt, Problem),
}

/// Why this device is not linked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Problem {
    /// What somebody typed is no code.
    NoCode,
    Invitation,
    FriendCode,
    Refused(GroupError),
    /// The server doesn't know such codes.
    Outdated,
    Offline,
    Lost,
}

impl Problem {
    fn explain(self) -> &'static str {
        match self {
            Self::NoCode => "That isn't the whole code. It looks like K7QM4-RTX9P.",
            Self::Invitation => {
                "This is an invitation to a group. The other device shows its code under Linked \
                 devices."
            }
            Self::FriendCode => {
                "This is a friend code. The other device shows its code under Linked devices."
            }
            Self::Refused(GroupError::InvalidInvite) => {
                "This code no longer works. Each one works once, for 10 minutes. Make a new one on \
                 the other device."
            }
            Self::Refused(GroupError::Invalid) => {
                "This is the code of this device. Enter it on the other one."
            }
            Self::Refused(GroupError::LimitReached) => {
                "The other device is linked with 8 devices already. Remove one there first."
            }
            // A recovery took the account of this very device to the other one.
            Self::Refused(GroupError::Forbidden) => {
                "The other device recovered the account of this one. Replace your identity in the \
                 settings under Profile, then use the code again."
            }
            Self::Refused(error) => explanation(error),
            Self::Outdated => NO_LINKS,
            Self::Offline => explanation(GroupError::Unavailable),
            Self::Lost => "The connection was lost on the way. Try again with the same code.",
        }
    }
}

/// What was typed as the code of another device: the code, also out of its
/// link, or what is wrong with it.
fn read(found: Option<Pasted>) -> Result<String, Problem> {
    match found {
        Some(Pasted::Device(code)) => Ok(code),
        Some(Pasted::Group(_) | Pasted::Elsewhere(_)) => Err(Problem::Invitation),
        Some(Pasted::Friend(_)) => Err(Problem::FriendCode),
        _ => Err(Problem::NoCode),
    }
}

impl Linking {
    fn offer(&mut self, code: String) {
        if !self.running() {
            *self = Self::Offered(code);
        }
    }

    /// The sheet was answered with yes.
    pub(super) fn accept(&mut self) {
        *self = match std::mem::take(self) {
            Self::Offered(code) | Self::Failed(Attempt { code, .. }, _) => {
                let by_link = true;
                Self::Wanted(Attempt { code, by_link })
            }
            other => other,
        };
    }

    /// Something was typed in the settings and sent.
    pub(super) fn enter(&mut self, typed: Result<String, Problem>) {
        if self.running() {
            return;
        }
        let attempt = |code| Attempt {
            code,
            by_link: false,
        };
        *self = match typed {
            Ok(code) => Self::Wanted(attempt(code)),
            Err(problem) => Self::Failed(attempt(String::new()), problem),
        };
    }

    /// The code to send now, and where its answer goes.
    pub(super) fn ask(&mut self) -> Option<(String, Sender<Redeemed>)> {
        let Self::Wanted(attempt) = self else {
            return None;
        };
        let (answer, waiting) = channel();
        let code = attempt.code.clone();
        *self = Self::Asked(attempt.clone(), waiting);
        Some((code, answer))
    }

    /// The account that this device may use now, and what that is called.
    fn poll(&mut self) -> Option<([u8; 32], Option<String>)> {
        let Self::Asked(attempt, answer) = self else {
            return None;
        };
        let problem = match answer.try_recv() {
            Err(TryRecvError::Empty) => return None,
            Ok(Redeemed::Linked { account, name }) => {
                *self = Self::Idle;
                return Some((account, name));
            }
            Ok(Redeemed::Refused(error)) => Problem::Refused(error),
            Ok(Redeemed::Outdated) => Problem::Outdated,
            Ok(Redeemed::Offline) => Problem::Offline,
            Ok(Redeemed::Lost) | Err(TryRecvError::Closed) => Problem::Lost,
        };
        *self = Self::Failed(attempt.clone(), problem);
        None
    }

    /// The sheet was closed. A code on its way goes on.
    fn close(&mut self) {
        if !self.running() {
            *self = Self::Idle;
        }
    }

    /// The typed text has changed, or its page is closed.
    fn forget(&mut self) {
        if matches!(self, Self::Failed(attempt, _) if !attempt.by_link) {
            *self = Self::Idle;
        }
    }

    fn running(&self) -> bool {
        matches!(self, Self::Wanted(_) | Self::Asked(..))
    }

    /// What is wrong with the code that was typed.
    fn problem(&self) -> Option<Problem> {
        match self {
            Self::Failed(attempt, problem) if !attempt.by_link => Some(*problem),
            _ => None,
        }
    }

    /// What the sheet asks about the code of a link.
    fn question(&self, around: &Around) -> Option<Question> {
        let problem = match self {
            // One press would give up what only a recovery code brings back.
            Self::Offered(_) if matches!(around.account, Account::Recovered(_)) => {
                return Some(Question::elsewhere(
                    "This device uses an account you recovered",
                    "To use the groups of another device instead, first go back to this device's \
                     own groups. You find that in the settings under Linked devices.",
                    "Open Linked devices",
                    Intent::LinkedDevices,
                ));
            }
            Self::Offered(_) => None,
            Self::Wanted(attempt) | Self::Asked(attempt, _) if attempt.by_link => None,
            Self::Failed(attempt, problem) if attempt.by_link => Some(*problem),
            _ => return None,
        };
        match problem {
            Some(Problem::Refused(GroupError::InvalidInvite)) => {
                return Some(Question::elsewhere(
                    "This code no longer works",
                    "Each one works once, for 10 minutes. Make a new one on the other device.",
                    "Enter another code",
                    Intent::EnterCode,
                ));
            }
            Some(Problem::Refused(GroupError::Invalid)) => {
                return Some(Question::elsewhere(
                    "This code is from this device",
                    "Open the link on the device that should get your groups.",
                    "Enter another code",
                    Intent::EnterCode,
                ));
            }
            _ => {}
        }
        let own = around.account == Account::Own;
        let after: Vec<_> = [
            (
                own && around.member,
                "The groups of this device stay here. You can switch back in Settings.",
            ),
            (
                !own,
                "This device already uses the groups of another device. A code from a different \
                 one replaces them.",
            ),
            (around.drafts, "What you were typing is cleared."),
            (
                around.recording,
                "Linking this device discards your recording that isn't sent yet.",
            ),
            (around.in_call, "Linking this device ends your call."),
        ]
        .into_iter()
        .filter_map(|(so, sentence)| so.then_some(sentence))
        .collect();
        let mut body = "You get the groups and direct messages of the device that shows this \
                        code. Only go on if it is yours."
            .to_owned();
        if !after.is_empty() {
            body = format!("{body}\n\n{}", after.join(" "));
        }
        Some(Question {
            title: "Use your groups on this device?",
            body,
            yes: "Link this device",
            leads: None,
            busy: self.running(),
            problem: problem.map(Problem::explain),
        })
    }
}

/// What else the sheet depends on.
struct Around {
    /// Whose groups are here, unless this device lost them.
    account: Account,
    /// There are any.
    member: bool,
    drafts: bool,
    recording: bool,
    in_call: bool,
}

/// The sheet for the code of a link.
#[derive(Debug, PartialEq, Eq)]
struct Question {
    title: &'static str,
    body: String,
    yes: &'static str,
    /// Where that leads. None links this device.
    leads: Option<Intent>,
    busy: bool,
    problem: Option<&'static str>,
}

impl Question {
    /// This code can't link the device, but there is something else to do.
    fn elsewhere(title: &'static str, body: &str, yes: &'static str, leads: Intent) -> Self {
        Self {
            title,
            body: body.to_owned(),
            yes,
            leads: Some(leads),
            busy: false,
            problem: None,
        }
    }
}

impl Groups {
    /// Asks whether to use the code that a link brought.
    pub fn offer_device_code(&mut self, code: String) {
        self.linking.offer(code);
    }

    /// Sends the code, and moves to the other account once it is allowed.
    pub(super) fn drive_linking(&mut self, ctx: &egui::Context, with: &Drive) {
        if let Some((account, name)) = self.linking.poll() {
            self.use_account(Some(account));
            self.intents.extend(name.map(Intent::TakeName));
            return;
        }
        if with.shown != super::Shown::Account(super::AccountSection::Devices) {
            self.linking.forget();
        }
        if let Some(runtime) = with.runtime
            && let Some(config) = group_config(with.store)
            && let Some(identity) = &with.store.identity
            && let Some((code, answer)) = self.linking.ask()
        {
            let (ctx, name) = (ctx.clone(), device_name(identity));
            runtime.spawn(async move {
                let _ = answer.send(redeem_device_link(config, code, Some(name)).await);
                ctx.request_repaint();
            });
        }
    }

    /// The sheet for the code of a link. It is over any screen.
    pub fn linking_sheet(&mut self, ctx: &egui::Context, pal: &Palette) {
        let around = Around {
            account: match self.connection() {
                Connection::Refused => Account::Own,
                _ => self.account,
            },
            member: direct::has_membership(&self.roster(), &self.me),
            drafts: self.chats.has_drafts(),
            recording: self.chats.has_recording(),
            in_call: self.voice.place().is_some(),
        };
        let Some(question) = self.linking.question(&around) else {
            return;
        };
        // Another question is another sheet, so that it is read out.
        let sheet = Confirm::new(question.title, question.title, &question.body, question.yes);
        let mut sheet = sheet.cancel("Not now").committed(question.busy);
        if question.leads.is_none() {
            // The Enter that brought the link here must not answer it.
            sheet = sheet.check_first();
        }
        match (sheet.error(question.problem).show(ctx, pal), question.leads) {
            (Some(Choice::Confirm), None) => self.linking.accept(),
            (Some(Choice::Confirm), Some(leads)) => {
                self.linking.close();
                self.intents.push(leads);
            }
            (Some(Choice::Cancel), _) => self.linking.close(),
            (None, _) => {}
        }
    }

    /// The field in the settings.
    pub(super) fn code_field(&mut self, ui: &mut Ui, pal: &Palette, member: bool) {
        let Content::Devices { entry, .. } = &mut self.private.content else {
            return;
        };
        let mut note = format!("{STAYING} You can switch back at any time.");
        if member {
            note = format!("{note} {SWITCHING}");
        }
        let busy = self.linking.running();
        let problem = self.linking.problem().map(Problem::explain);
        let ready = !entry.trim().is_empty();
        let sent = SettingsGroup::new()
            .title("Use the groups of another device")
            .note(&note)
            .show(ui, pal, |ui| {
                let field = Field::new("Code from the other device", entry)
                    .hint("Code from the other device")
                    .limit(2048)
                    .mono()
                    .error(problem);
                let row = SettingsRow::new("").icon(Icon::Link);
                let (field, clicked) = row.edit(ui, pal, field, |ui| {
                    let button = Button::neutral("Link this device");
                    button.busy(busy).enabled(ready).show(ui, pal).clicked()
                });
                if field.changed() {
                    self.linking.forget();
                }
                (clicked || submitted(ui, &field)) && ready
            });
        let Some((server, _)) = self.owner.as_ref().filter(|_| sent) else {
            return;
        };
        match Pasted::answer(entry, server) {
            // The app explains it, and offers to go to that server.
            Some(link @ Pasted::Elsewhere(AppLink::Device { .. })) => {
                self.intents.push(Intent::Follow(link));
            }
            found => self.linking.enter(read(found)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CODE: &str = "K7QM4RTX9P";
    const NOBODY: Around = Around {
        account: Account::Own,
        member: false,
        drafts: false,
        recording: false,
        in_call: false,
    };

    fn state(linking: &Linking) -> String {
        let from = |attempt: &Attempt| match attempt.by_link {
            true => format!("link {}", attempt.code),
            false => format!("typed {}", attempt.code),
        };
        match linking {
            Linking::Idle => "idle".into(),
            Linking::Offered(code) => format!("offered {code}"),
            Linking::Wanted(attempt) => format!("wanted, {}", from(attempt)),
            Linking::Asked(attempt, _) => format!("asked, {}", from(attempt)),
            Linking::Failed(attempt, problem) => format!("{problem:?}, {}", from(attempt)),
        }
    }

    fn offered() -> Linking {
        let mut linking = Linking::default();
        linking.offer(CODE.into());
        linking
    }

    fn typed() -> Linking {
        let mut linking = Linking::default();
        linking.enter(Ok(CODE.into()));
        linking
    }

    /// The code goes out, and this comes back.
    fn answered(mut linking: Linking, found: Redeemed) -> (Linking, Option<[u8; 32]>) {
        let (code, answer) = linking.ask().expect("a code to send");
        assert_eq!(code, CODE);
        assert!(linking.poll().is_none(), "nobody answered yet");
        assert!(linking.running() && linking.ask().is_none(), "only once");
        assert!(answer.send(found).is_ok());
        let account = linking.poll().map(|(account, _)| account);
        (linking, account)
    }

    #[test]
    fn a_link_is_used_only_after_a_yes() {
        let mut linking = offered();
        assert!(linking.ask().is_none() && linking.poll().is_none());
        assert_eq!(state(&linking), "offered K7QM4RTX9P");
        linking.close();
        assert_eq!(state(&linking), "idle");
        let mut linking = offered();
        linking.accept();
        assert_eq!(state(&linking), "wanted, link K7QM4RTX9P");
        let name = Some("Sam".into());
        let account = [2; 32];
        let (linking, linked) = answered(linking, Redeemed::Linked { account, name });
        assert_eq!(linked, Some(account));
        assert_eq!(state(&linking), "idle");
        // A sheet that has nothing to ask can't start anything.
        let mut linking = Linking::default();
        linking.accept();
        assert!(linking.ask().is_none());
    }

    #[test]
    fn nothing_gets_in_the_way_of_a_code_that_is_on_its_way() {
        for asked in [false, true] {
            let mut linking = typed();
            let answer = asked.then(|| linking.ask().expect("a code to send").1);
            let before = state(&linking);
            linking.offer("ZZZZZ22222".into());
            linking.enter(Ok("ZZZZZ22222".into()));
            linking.enter(Err(Problem::NoCode));
            linking.accept();
            linking.forget();
            linking.close();
            assert_eq!(state(&linking), before);
            drop(answer);
        }
        // Nobody answers any more once the task behind it is gone.
        let mut linking = typed();
        drop(linking.ask());
        assert!(linking.poll().is_none());
        assert_eq!(state(&linking), "Lost, typed K7QM4RTX9P");
    }

    #[test]
    fn a_failure_shows_where_the_code_came_from() {
        let refused = || Redeemed::Refused(GroupError::LimitReached);
        let (mut by_hand, _) = answered(typed(), refused());
        let full = Problem::Refused(GroupError::LimitReached);
        assert_eq!(by_hand.problem(), Some(full));
        assert!(by_hand.question(&NOBODY).is_none());
        // Until something else is typed, or the page closes.
        by_hand.forget();
        assert_eq!(state(&by_hand), "idle");

        let mut linking = offered();
        linking.accept();
        let (mut by_link, _) = answered(linking, refused());
        assert_eq!(
            by_link.problem(),
            None,
            "the field has nothing to do with it"
        );
        let question = by_link.question(&NOBODY).expect("the sheet stays");
        assert_eq!(question.problem, Some(full.explain()));
        by_link.forget();
        by_link.accept();
        assert_eq!(state(&by_link), "wanted, link K7QM4RTX9P", "once more");
        assert!(by_link.question(&NOBODY).is_some_and(|q| q.busy));

        // A link takes the place of what went wrong before.
        let (mut again, _) = answered(typed(), refused());
        again.offer(CODE.into());
        assert_eq!(state(&again), "offered K7QM4RTX9P");
        again.enter(Err(Problem::NoCode));
        assert_eq!(again.problem(), Some(Problem::NoCode));
    }

    #[test]
    fn every_way_to_fail_says_what_to_do() {
        let mut said = vec![];
        for (found, problem) in [
            (Redeemed::Outdated, Problem::Outdated),
            (Redeemed::Offline, Problem::Offline),
            (Redeemed::Lost, Problem::Lost),
            (
                Redeemed::Refused(GroupError::InvalidInvite),
                Problem::Refused(GroupError::InvalidInvite),
            ),
            (
                Redeemed::Refused(GroupError::Invalid),
                Problem::Refused(GroupError::Invalid),
            ),
            (
                Redeemed::Refused(GroupError::LimitReached),
                Problem::Refused(GroupError::LimitReached),
            ),
            (
                Redeemed::Refused(GroupError::Forbidden),
                Problem::Refused(GroupError::Forbidden),
            ),
            (
                Redeemed::Refused(GroupError::RateLimited),
                Problem::Refused(GroupError::RateLimited),
            ),
        ] {
            let (linking, account) = answered(typed(), found);
            assert_eq!((linking.problem(), account), (Some(problem), None));
            said.push(problem.explain());
        }
        let typed = [Problem::NoCode, Problem::Invitation, Problem::FriendCode];
        said.extend(typed.map(Problem::explain));
        let all = said.len();
        said.sort_unstable();
        said.dedup();
        assert_eq!(said.len(), all, "each has words of its own");
        for word in ["key", "token", "identity", "account code"] {
            // Whoever recovered an account knows the word from there.
            let mut said = said.iter().filter(|said| !said.contains("recovered"));
            assert!(
                said.all(|said| !said.to_lowercase().contains(word)),
                "{word}"
            );
        }
    }

    #[test]
    fn the_sheet_says_what_changes_on_this_device() {
        let ask = |around: Around| offered().question(&around).expect("a sheet");
        let first = ask(NOBODY);
        assert!(first.leads.is_none() && !first.busy && first.problem.is_none());
        assert_eq!(first.title, "Use your groups on this device?");
        assert!(!first.body.contains('\n'), "there is nothing here yet");
        let own = "The groups of this device stay here. You can switch back in Settings.";
        let other = "This device already uses the groups of another device. A code from a \
                     different one replaces them.";
        for (account, stays) in [(Account::Own, own), (Account::Linked([1; 32]), other)] {
            let lost = " Linking this device discards your recording that isn't sent yet.";
            for (drafts, recording, in_call, more) in [
                (false, false, false, ""),
                (true, false, false, " What you were typing is cleared."),
                (false, true, false, lost),
                (false, false, true, " Linking this device ends your call."),
            ] {
                let question = ask(Around {
                    account,
                    member: true,
                    drafts,
                    recording,
                    in_call,
                });
                assert!(question.leads.is_none() && question.title == first.title);
                assert_eq!(question.body, format!("{}\n\n{stays}{more}", first.body));
            }
        }
        // Nobody gives up an account that they recovered without another look.
        let recovered = ask(Around {
            account: Account::Recovered([1; 32]),
            ..NOBODY
        });
        assert_eq!(recovered.title, "This device uses an account you recovered");
        assert_eq!(recovered.leads, Some(Intent::LinkedDevices));
    }

    #[test]
    fn a_code_that_can_never_work_here_makes_room_for_another_one() {
        for (error, title) in [
            (GroupError::InvalidInvite, "This code no longer works"),
            (GroupError::Invalid, "This code is from this device"),
        ] {
            let mut linking = offered();
            linking.accept();
            let (linking, _) = answered(linking, Redeemed::Refused(error));
            let question = linking.question(&NOBODY).expect("the sheet stays");
            assert_eq!(question.title, title);
            assert_eq!(question.leads, Some(Intent::EnterCode));
            assert_eq!(question.problem, None);
        }
    }

    #[test]
    fn what_was_typed_is_a_code_or_says_what_else_it_is() {
        const HERE: &str = "https://clarity.example";
        let read = |typed: &str| read(Pasted::answer(typed, HERE));
        for typed in ["k7qm4 rtx9p", CODE, &format!("{HERE}/link#k7qm4-rtx9p")] {
            assert_eq!(read(typed), Ok(CODE.into()), "{typed}");
        }
        let token = "0123456789abcdef0123456789abcdef";
        for (typed, problem) in [
            ("K7QM4", Problem::NoCode),
            ("K7QM4-RTX", Problem::NoCode),
            ("https://clarity.example/link#K7QM4", Problem::NoCode),
            ("https://clarity.example/r/one#secret", Problem::NoCode),
            (token, Problem::Invitation),
            (&format!("{HERE}/join#{token}"), Problem::Invitation),
            ("clr-ABCD-EFGH", Problem::FriendCode),
        ] {
            assert_eq!(read(typed), Err(problem), "{typed}");
        }
    }
}
