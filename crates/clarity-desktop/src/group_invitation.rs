//! An invitation that somebody opened: who sent it, the group it is for, and
//! the way in. It never joins by itself.
use super::{
    Connection, Drive, Groups, Intent, Place, Roster, Task, explanation, members::SHOW_ME,
};
use crate::{
    icons::{self, Icon},
    page::page_header,
    settings::server_address,
    theme::{Palette, medium},
    ui::{
        Button, Presence, Size, Tone, avatar_with, banner, card, centered_column, centered_text,
        keyed, plain, skeleton, starts_here, strong, switch_row,
    },
};
use clarity_client::presence::{Previewed, preview_invitation};
use clarity_identity::{Store, UsedInvitation};
use clarity_protocol::{GroupCommand, GroupError, GroupSnapshot, InvitationPreview, code};
use egui::{FontId, Ui};
use std::time::Instant;
use tokio::sync::oneshot::{Receiver, Sender, channel, error::TryRecvError};

/// What the server says about the group. An older one says nothing, and joining
/// finds out.
type Offer = Option<InvitationPreview>;

/// The invitation at [`Place::Invitation`], and gone with that place. Its code
/// lets somebody in, so it is not `Debug` and is never saved.
pub(super) struct Invitation {
    code: String,
    lead: Lead,
}

/// Where the invitation leads.
///
/// ```text
/// Wanted  --a frame while the app is online-->    Asked
/// Asked   --the server shows the group-->         Told
/// Asked   --the server is too old to say-->       Told, about nothing
/// Asked   --the code lets nobody in-->            Gone
/// Asked   --no answer-->                          Offline
/// Asked   --no answer now-->                      Busy
/// Offline | Busy  --"Try again"-->                Wanted
/// Told    --joining: the code is used up-->       Gone
/// Told    --joining: this account may not-->      Refused
/// Told    --joining: this account is in it-->     Member
/// Told    --joining: a limit is reached-->        Wanted, because the group says
///                                                 whether it is the one that is full
/// ```
///
/// Asked owns the answer it waits for, so a late one dies with it. Wanted and
/// Asked keep what the server said before, and the page goes on showing that.
/// Gone, Refused and Member are terminal. Neither that somebody is joining nor
/// that they are in the group is kept here. The command line and the roster
/// know that, see [`Invitation::view`].
enum Lead {
    Wanted(Offer),
    Asked(Offer, Receiver<Previewed>),
    Told(Offer),
    Offline,
    Busy,
    Gone(Offer),
    Refused(Offer),
    Member(Offer),
}

impl Lead {
    /// Asks through this, if it is time to.
    fn ask(&mut self) -> Option<Sender<Previewed>> {
        let Self::Wanted(offer) = self else {
            return None;
        };
        let (answer, waiting) = channel();
        *self = Self::Asked(offer.take(), waiting);
        Some(answer)
    }

    /// What it waits for has arrived.
    fn poll(&mut self) {
        let Self::Asked(offer, answer) = self else {
            return;
        };
        *self = match answer.try_recv() {
            Ok(Previewed::Offered(offer)) => Self::Told(Some(offer)),
            Ok(Previewed::Untold) => Self::Told(None),
            Ok(Previewed::Gone) => Self::Gone(offer.take()),
            Ok(Previewed::Busy) => Self::Busy,
            Ok(Previewed::Offline) | Err(TryRecvError::Closed) => Self::Offline,
            Err(TryRecvError::Empty) => return,
        };
    }

    fn again(&mut self) {
        if matches!(self, Self::Offline | Self::Busy) {
            *self = Self::Wanted(None);
        }
    }

    /// The server did not let this account in.
    fn refused(&mut self, error: GroupError) {
        let Self::Told(offer) = self else {
            return;
        };
        let offer = offer.take();
        *self = match error {
            GroupError::InvalidInvite => Self::Gone(offer),
            GroupError::Forbidden => Self::Refused(offer),
            GroupError::Conflict => Self::Member(offer),
            GroupError::LimitReached if offer.is_some() => Self::Wanted(offer),
            _ => Self::Told(offer),
        };
    }

    fn offer(&self) -> Option<&InvitationPreview> {
        match self {
            Self::Wanted(offer)
            | Self::Asked(offer, _)
            | Self::Told(offer)
            | Self::Gone(offer)
            | Self::Refused(offer)
            | Self::Member(offer) => offer.as_ref(),
            Self::Offline | Self::Busy => None,
        }
    }
}

/// What the page shows.
#[derive(Clone, Debug, PartialEq, Eq)]
enum View {
    /// The server has not answered yet.
    Looking,
    /// There is nothing to join, but maybe something else to do.
    Result {
        group: Option<String>,
        title: String,
        text: &'static str,
        next: Option<Act>,
    },
    /// The way in, and why it did not work the last time.
    Offer {
        group: Option<String>,
        title: String,
        members: Option<u32>,
        joining: bool,
        problem: Option<String>,
    },
}

/// What its buttons do.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Act {
    Join,
    Again,
    Open(String),
    Leave,
}

/// What else the page depends on.
struct Around<'a> {
    roster: &'a [GroupSnapshot],
    connection: Connection,
    /// What is wrong with it.
    trouble: Option<&'static str>,
    /// Joining through this invitation.
    task: Task,
    /// The group that this code led into before.
    used: Option<&'a str>,
}

impl Invitation {
    fn new(code: String) -> Self {
        let lead = Lead::Wanted(None);
        Self { code, lead }
    }

    pub(super) fn offer(&self) -> Option<&InvitationPreview> {
        self.lead.offer()
    }

    /// The server answers, in the demo and in tests.
    #[cfg(any(test, debug_assertions))]
    pub(super) fn found(&mut self, found: Previewed) {
        let answer = self.lead.ask().expect("it was asked before");
        let _ = answer.send(found);
        self.lead.poll();
    }

    /// Whether this command joins through it.
    fn joins(&self, command: &GroupCommand) -> bool {
        matches!(command, GroupCommand::Redeem { token } if *token == self.code)
    }

    fn view(&self, around: &Around) -> View {
        let offer = self.offer();
        let group = offer.map(|offer| offer.group.clone());
        let its = |unknown: &str| group.clone().unwrap_or_else(|| unknown.to_owned());
        let result = |title: String, text, next| View::Result {
            group: group.clone(),
            title,
            text,
            next,
        };
        let known = offer.map(|offer| offer.id.as_str()).or(around.used);
        if let Some(there) = around.roster.iter().find(|g| Some(g.id.as_str()) == known) {
            return View::Result {
                group: Some(there.name.clone()),
                title: format!("You're already in {}", there.name),
                text: "",
                next: Some(Act::Open(there.id.clone())),
            };
        }
        let again = Some(Act::Again);
        let refused = |text| result(format!("You can't join {}", its("this group")), text, None);
        let joining = match &self.lead {
            Lead::Wanted(None) | Lead::Asked(None, _) => return View::Looking,
            Lead::Wanted(_) | Lead::Asked(..) => true,
            Lead::Told(_) => around.task.running(),
            Lead::Offline => {
                let text = "Check your connection, then try again.";
                return result("Can't reach the server".into(), text, again);
            }
            Lead::Busy => {
                let text = "Wait a moment, then try again.";
                return result("The server is busy".into(), text, again);
            }
            Lead::Gone(_) => {
                let text = "Each one is for one person and a limited time. Ask for a new one.";
                return result("This invitation no longer works".into(), text, None);
            }
            Lead::Refused(_) => {
                return refused("Ask whoever runs the group if you think this is a mistake.");
            }
            Lead::Member(_) => {
                return result(format!("You're already in {}", its("this group")), "", None);
            }
        };
        match around.connection {
            Connection::NotEnabled => {
                let title = "Groups aren't turned on for this server";
                return result(title.into(), "Whoever runs the server turns them on.", None);
            }
            Connection::Refused => return refused(around.trouble.unwrap_or_default()),
            _ => {}
        }
        let from = offer.and_then(|offer| offer.from.as_deref());
        View::Offer {
            title: match (&group, from) {
                (Some(group), Some(from)) => format!("{from} invited you to {group}"),
                _ => format!("You're invited to {}", its("a group")),
            },
            members: offer.map(|offer| offer.members),
            joining,
            problem: match (around.task, offer) {
                _ if joining => None,
                (_, Some(offer)) if offer.full => Some(format!(
                    "This group is full. Ask {} to make room, then try again.",
                    from.unwrap_or("whoever invited you"),
                )),
                (Task::Failed(error), offer) => Some(match (error, offer) {
                    (GroupError::LimitReached, Some(_)) => {
                        "You're in as many groups as one person can be. Leave one, then try again."
                            .into()
                    }
                    (GroupError::LimitReached, None) => {
                        "This group is full, or you're in too many groups.".into()
                    }
                    (GroupError::Unavailable, _) => {
                        "The connection was lost before you were in. Try again.".into()
                    }
                    (error, _) => explanation(error).into(),
                }),
                _ => None,
            },
            group,
        }
    }
}

/// Following one.
impl Groups {
    /// The page that says where an invitation leads, and asks before it joins.
    pub fn open_invitation(&mut self, code: String) {
        // What failed elsewhere was read there.
        self.dismiss_failure();
        self.arrive(Place::Invitation);
        self.invitation = Some(Invitation::new(code));
    }

    /// Asks the server about it, and lets go of it when another page shows.
    pub(super) fn drive_invitation(&mut self, ctx: &egui::Context, with: &Drive) {
        if self.place() != Some(&Place::Invitation) {
            self.invitation = None;
        }
        let Some(Invitation { code, lead }) = &mut self.invitation else {
            return;
        };
        lead.poll();
        if let Some(runtime) = with.runtime
            && let Some(answer) = lead.ask()
        {
            let server = server_address(&with.store.settings.signaling_server);
            let server = server.and_then(|server| server.parse().ok());
            let (ctx, code) = (ctx.clone(), code.clone());
            runtime.spawn(async move {
                let found = match server {
                    Some(server) => preview_invitation(&server, code).await,
                    None => Previewed::Offline,
                };
                let _ = answer.send(found);
                ctx.request_repaint();
            });
        }
    }

    pub(super) fn join(&mut self) {
        let Some(invitation) = &self.invitation else {
            return;
        };
        let token = invitation.code.clone();
        // Only a list from before tells which group is new.
        if !self.loaded() {
            self.refresh();
        }
        self.issue(GroupCommand::Redeem { token });
    }

    /// Joining failed. The list may still have the group, because an answer
    /// can get lost after the server let somebody in.
    pub(super) fn not_joined(&mut self, command: &GroupCommand, error: GroupError, now: Instant) {
        if let Some(invitation) = &mut self.invitation
            && invitation.joins(command)
        {
            invitation.lead.refused(error);
            self.requests.read_soon(now);
        }
    }

    /// The code that may have led into a group that is new in the list: it was
    /// just used, or trying to use it failed.
    pub(super) fn code_in_use(&self, own: Option<&GroupCommand>) -> Option<String> {
        if let Some(GroupCommand::Redeem { token }) = own {
            return Some(token.clone());
        }
        let invitation = self.invitation.as_ref()?;
        let failed = self.task(|c| invitation.joins(c)).error().is_some();
        failed.then(|| invitation.code.clone())
    }

    /// Notes where this code led, for whoever comes back with it.
    pub(super) fn led_into(&mut self, code: &str, group: &GroupSnapshot) {
        self.intents.push(Intent::UsedInvitation(UsedInvitation {
            digest: digest(code),
            group: group.id.clone(),
        }));
    }
}

/// Names a code and opens nothing.
fn digest(code: &str) -> String {
    code::encode(code.as_bytes())
}

/// Drawing.
impl Groups {
    pub(super) fn invitation_page(&mut self, ui: &mut Ui, pal: &Palette, store: &Store) {
        let title = |ui: &mut Ui| {
            icons::show(ui, Icon::Link, 18.0, pal.text_muted);
            ui.add(plain(strong("Invitation", 15.0, pal.text_bright)));
        };
        page_header(ui, pal, title, |_| {});
        let Some(invitation) = &self.invitation else {
            return;
        };
        let digest = digest(&invitation.code);
        let mut used = store.settings.used_invitations.iter();
        let roster: Roster = self.roster();
        let view = invitation.view(&Around {
            roster: &roster,
            connection: self.connection(),
            trouble: self.trouble(),
            task: self.task(|c| invitation.joins(c)),
            used: used
                .find(|used| used.digest == digest)
                .map(|used| used.group.as_str()),
        });
        const WIDTH: f32 = 400.0;
        let hidden = &mut self.forms.hidden;
        let act = centered_column(ui, WIDTH, |ui| {
            let margin = egui::Margin::same(24);
            card(ui, pal.card, pal.border_soft, margin, |ui| {
                ui.set_width(ui.available_width());
                ui.spacing_mut().item_spacing.y = 0.0;
                view.show(ui, pal, hidden)
            })
        });
        match act {
            Some(Act::Join) => self.join(),
            Some(Act::Again) => {
                if let Some(invitation) = &mut self.invitation {
                    invitation.lead.again();
                }
            }
            Some(Act::Open(group)) => self.open_group(&group),
            Some(Act::Leave) => self.open_add(),
            None => {}
        }
    }
}

impl View {
    fn show(self, ui: &mut Ui, pal: &Palette, hidden: &mut bool) -> Option<Act> {
        match self {
            Self::Looking => {
                skeleton(ui, pal, 4);
                None
            }
            Self::Result {
                group,
                title,
                text,
                next,
            } => keyed(ui, title.clone(), |ui| {
                who(ui, pal, group.as_deref(), &title, text);
                let label = match &next {
                    Some(Act::Again) => "Try again",
                    _ => "Open group",
                };
                answers(
                    ui,
                    pal,
                    next.map(|act| (Button::primary(label), act)),
                    false,
                )
            }),
            Self::Offer {
                group,
                title,
                members,
                joining,
                problem,
            } => keyed(ui, "offer", |ui| {
                let members = members.map_or(String::new(), |count| match count {
                    1 => "1 member".into(),
                    count => format!("{count} members"),
                });
                who(ui, pal, group.as_deref(), &title, &members);
                ui.add_space(14.0);
                let sub = "Members of the group see it. You can change it in the group's menu.";
                if switch_row(ui, pal, !*hidden, SHOW_ME, sub) {
                    *hidden = !*hidden;
                }
                if let Some(problem) = problem {
                    ui.add_space(10.0);
                    banner(ui, pal, Tone::Error, &problem, None);
                }
                let join = Button::primary("Join group").busy(joining);
                answers(ui, pal, Some((join, Act::Join)), joining)
            }),
        }
    }
}

/// The group and what this is about.
fn who(ui: &mut Ui, pal: &Palette, group: Option<&str>, title: &str, line: &str) {
    ui.vertical_centered(|ui| {
        if let Some(group) = group {
            avatar_with(ui, pal, 64.0, group, Presence::None);
            ui.add_space(16.0);
        }
        let font = FontId::new(17.0, medium());
        starts_here(&centered_text(ui, title, font, pal.text_bright));
        if !line.is_empty() {
            ui.add_space(4.0);
            centered_text(ui, line, FontId::proportional(13.5), pal.text_muted);
        }
    });
}

/// The way back, and beside it what else there is to do. While it joins,
/// leaving would not stop that.
fn answers(ui: &mut Ui, pal: &Palette, next: Option<(Button, Act)>, busy: bool) -> Option<Act> {
    ui.add_space(20.0);
    let large = |button: Button, ui: &mut Ui| {
        let button = button.size(Size::Large).full_width();
        button.show(ui, pal).clicked()
    };
    // What went wrong comes and goes above them.
    keyed(ui, "answers", |ui| {
        let Some((button, act)) = next else {
            return large(Button::neutral("Back"), ui).then_some(Act::Leave);
        };
        ui.columns(2, |columns| {
            let back = Button::neutral("Not now").enabled(!busy);
            let leave = large(back, &mut columns[0]);
            let next = large(button, &mut columns[1]);
            match (leave, next) {
                (true, _) => Some(Act::Leave),
                (_, true) => Some(act),
                _ => None,
            }
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::groups::channel_notifications::tests::group as crew;

    fn preview(full: bool, from: Option<&str>) -> InvitationPreview {
        InvitationPreview {
            id: "film".into(),
            group: "Film club".into(),
            members: 5,
            full,
            from: from.map(str::to_owned),
        }
    }

    fn offered() -> Previewed {
        Previewed::Offered(preview(false, Some("Mara")))
    }

    /// An invitation after the server answered this.
    fn after(found: Previewed) -> Invitation {
        let mut invitation = Invitation::new("code".into());
        invitation.found(found);
        invitation
    }

    fn view(invitation: &Invitation, connection: Connection, task: Task) -> View {
        invitation.view(&Around {
            roster: &[],
            connection,
            trouble: Some("This device can't."),
            task,
            used: None,
        })
    }

    /// Its title, what it says below, and the button that is not the way back.
    fn result(view: View) -> (String, &'static str, Option<Act>) {
        let View::Result {
            title, text, next, ..
        } = view
        else {
            panic!("there is something to join: {view:?}");
        };
        (title, text, next)
    }

    fn problem(invitation: &Invitation, task: Task) -> Option<String> {
        let View::Offer {
            joining, problem, ..
        } = view(invitation, Connection::Ready, task)
        else {
            panic!("there is nothing to join");
        };
        assert_eq!(joining, task.running());
        problem
    }

    #[test]
    fn the_server_is_asked_once_and_again_only_when_it_had_no_answer() {
        let mut lead = Lead::Wanted(None);
        lead.poll();
        let answer = lead.ask().expect("nobody asked yet");
        assert!(lead.ask().is_none(), "one question at a time");
        lead.poll();
        lead.again();
        assert!(matches!(lead, Lead::Asked(None, _)), "no answer yet");
        let _ = answer.send(Previewed::Busy);
        lead.poll();
        assert!(matches!(lead, Lead::Busy));
        lead.again();
        // The app closes, or the question fails without an answer.
        drop(lead.ask());
        lead.poll();
        assert!(matches!(lead, Lead::Offline));
        lead.again();
        let _ = lead.ask().expect("asked again").send(offered());
        lead.poll();
        assert_eq!(lead.offer().map(|offer| offer.members), Some(5));
        lead.again();
        assert!(matches!(lead, Lead::Told(Some(_))), "that was an answer");
        assert!(matches!(after(Previewed::Untold).lead, Lead::Told(None)));
        assert!(matches!(after(Previewed::Gone).lead, Lead::Gone(None)));
    }

    #[test]
    fn a_refusal_says_whether_trying_again_makes_sense() {
        let refused = |found, error| {
            let mut lead = after(found).lead;
            lead.refused(error);
            lead
        };
        let of = |error| refused(offered(), error);
        assert!(matches!(of(GroupError::InvalidInvite), Lead::Gone(Some(_))));
        assert!(matches!(of(GroupError::Forbidden), Lead::Refused(Some(_))));
        assert!(matches!(of(GroupError::Conflict), Lead::Member(Some(_))));
        for error in [GroupError::Unavailable, GroupError::RateLimited] {
            assert!(matches!(of(error), Lead::Told(Some(_))));
        }
        // The server has one word for two limits, and an old one no answer.
        let limit = GroupError::LimitReached;
        assert!(matches!(of(limit), Lead::Wanted(Some(_))));
        let old = refused(Previewed::Untold, limit);
        assert!(matches!(old, Lead::Told(None)));
        // What nobody asked about any more changes nothing.
        let mut lead = after(Previewed::Offline).lead;
        lead.refused(GroupError::InvalidInvite);
        assert!(matches!(lead, Lead::Offline));
    }

    #[test]
    fn it_says_who_invites_and_to_what() {
        let offer = |found| {
            let shown = view(&after(found), Connection::Ready, Task::Idle);
            let View::Offer { title, members, .. } = shown else {
                panic!("there is nothing to join");
            };
            (title, members)
        };
        let title = "Mara invited you to Film club";
        assert_eq!(offer(offered()), (title.into(), Some(5)));
        let nameless = Previewed::Offered(preview(false, None));
        let title = "You're invited to Film club";
        assert_eq!(offer(nameless), (title.into(), Some(5)));
        let title = "You're invited to a group";
        assert_eq!(offer(Previewed::Untold), (title.into(), None));
        let new = Invitation::new("code".into());
        let looking = view(&new, Connection::Ready, Task::Idle);
        assert_eq!(looking, View::Looking);
    }

    #[test]
    fn where_nothing_can_be_joined_it_says_why_and_what_to_do() {
        let of = |found| result(view(&after(found), Connection::Ready, Task::Idle));
        let again = Some(Act::Again);
        let (title, text, next) = of(Previewed::Offline);
        assert_eq!(
            (title.as_str(), next),
            ("Can't reach the server", again.clone())
        );
        assert_eq!(text, "Check your connection, then try again.");
        let (title, _, next) = of(Previewed::Busy);
        assert_eq!((title.as_str(), next), ("The server is busy", again));
        let (title, text, next) = of(Previewed::Gone);
        assert_eq!(
            (title.as_str(), next),
            ("This invitation no longer works", None)
        );
        assert!(text.starts_with("Each one is for one person and a limited time."));
        let refused = |error, connection| {
            let mut invitation = after(offered());
            if let Some(error) = error {
                invitation.lead.refused(error);
            }
            result(view(&invitation, connection, Task::Idle))
        };
        let (title, text, _) = refused(Some(GroupError::Forbidden), Connection::Ready);
        assert_eq!(title, "You can't join Film club");
        assert!(text.starts_with("Ask whoever runs the group"));
        let (title, text, _) = refused(None, Connection::Refused);
        assert_eq!(title, "You can't join Film club");
        assert_eq!(text, "This device can't.");
        let (title, ..) = refused(None, Connection::NotEnabled);
        assert_eq!(title, "Groups aren't turned on for this server");
        let (title, _, next) = refused(Some(GroupError::Conflict), Connection::Ready);
        assert_eq!(
            (title.as_str(), next),
            ("You're already in Film club", None)
        );
    }

    #[test]
    fn whoever_is_in_the_group_goes_there_and_joins_nothing() {
        let groups = [GroupSnapshot {
            id: "film".into(),
            name: "Film club".into(),
            ..crew()
        }];
        let of = |found, used| {
            let view = after(found).view(&Around {
                roster: &groups,
                connection: Connection::Ready,
                trouble: None,
                task: Task::Idle,
                used,
            });
            matches!(view, View::Offer { .. }) || {
                let (title, _, next) = result(view);
                assert!(next.is_none() || next == Some(Act::Open("film".into())));
                assert_eq!(next.is_some(), title == "You're already in Film club");
                next.is_none()
            }
        };
        assert!(!of(offered(), None), "the offer has the group of the list");
        // The link that let them in is still in their messages.
        assert!(!of(Previewed::Gone, Some("film")));
        assert!(of(Previewed::Gone, Some("left since")));
        assert!(of(Previewed::Gone, None));
    }

    #[test]
    fn a_failed_attempt_says_what_would_help() {
        let open = after(offered());
        assert_eq!(problem(&open, Task::Idle), None);
        assert_eq!(problem(&open, Task::Running), None);
        let failed = |invitation: &Invitation, error| {
            problem(invitation, Task::Failed(error)).expect("it failed")
        };
        let lost = failed(&open, GroupError::Unavailable);
        assert_eq!(
            lost,
            "The connection was lost before you were in. Try again."
        );
        let limit = failed(&open, GroupError::LimitReached);
        assert!(limit.starts_with("You're in as many groups"), "{limit}");
        let either = failed(&after(Previewed::Untold), GroupError::LimitReached);
        assert_eq!(either, "This group is full, or you're in too many groups.");
        let busy = failed(&open, GroupError::RateLimited);
        assert_eq!(busy, explanation(GroupError::RateLimited));
        // Nobody has to try before they hear that there is no room.
        for (from, who) in [(Some("Mara"), "Mara"), (None, "whoever invited you")] {
            let full = after(Previewed::Offered(preview(true, from)));
            let why = problem(&full, Task::Idle).expect("there is no room");
            let words = format!("This group is full. Ask {who} to make room, then try again.");
            assert_eq!(why, words);
        }
    }

    #[test]
    fn the_group_stays_on_screen_while_the_server_is_asked_which_limit_it_was() {
        let mut open = after(offered());
        open.lead.refused(GroupError::LimitReached);
        for _ in 0..2 {
            let shown = view(
                &open,
                Connection::Ready,
                Task::Failed(GroupError::LimitReached),
            );
            let View::Offer {
                joining, problem, ..
            } = shown
            else {
                panic!("the group is gone");
            };
            assert!(joining && problem.is_none());
            let _waiting = open.lead.ask();
        }
    }
}
