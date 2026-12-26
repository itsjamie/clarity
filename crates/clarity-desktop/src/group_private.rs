//! What the open page holds and nothing else may see: codes the user typed,
//! codes the server hands out once, and lists it sends only when asked.
use super::devices::{Device, LinkSheet};
use clarity_protocol::{GroupCommand, GroupReply, GroupSnapshot, SharedName};

/// The parts of the app's settings that belong to the groups account.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AccountSection {
    Blocks,
    Devices,
    Recovery,
}

/// The pages that hold something private.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) enum Page {
    #[default]
    Other,
    Add,
    /// The invitations of one group.
    Invitations(String),
    Account(AccountSection),
}

/// The content of the page that is open now.
///
/// ```text
/// any          --another page or screen shows-->  that page, empty, with a new ticket
/// Invitations  --created-->    holds the code once
/// Recovery     --issued-->     holds the code once
/// Blocks       --answered-->   holds the list
/// Devices | Recovery  --answered | denied-->  holds what this device may do, see `Access`
/// Devices      --a code for one more device-->  see `LinkSheet`
/// any          --dismissed | connection lost-->   the code is dropped, but not one for a device
/// Invitations  --refreshed | the invitation is gone-->   the code is dropped
/// any          --the server took what was typed-->   the field is empty
/// ```
///
/// Typed text stays until the server accepts the command that uses it, so a
/// refusal never costs a pasted code. An answer is kept only by the page
/// that asked: it carries that page's ticket, and closing the page retires
/// the ticket. No terminal state.
#[derive(Default)]
pub(super) struct Private {
    ticket: u64,
    pub(super) content: Content,
}

// Not Debug, so nothing here can end up in a log.
#[derive(Default)]
pub(super) enum Content {
    #[default]
    Nothing,
    /// What was pasted to join with. It is wrong once "Continue" could not
    /// read it, until it changes.
    Add { link: String, wrong: bool },
    Invitations {
        group: String,
        /// How long the next one works.
        life: Life,
        fresh: Option<Invite>,
    },
    Blocks {
        codes: Option<Vec<String>>,
        /// What people on the list call themselves, as far as the server says.
        names: Vec<SharedName>,
        entry: String,
    },
    Devices {
        access: Access,
        sheet: LinkSheet,
        /// The code of the device whose groups this one is to use.
        entry: String,
        /// A sheet asks whether to give up the account that this device
        /// recovered.
        leaving: bool,
    },
    Recovery {
        access: Access,
        code: Option<String>,
        entry: String,
        /// The user wants to read what they type.
        shown: bool,
    },
}

/// Whether this device looks after the account, and the other devices it lets
/// in. A device that was only let in can't see or change them, and can't make
/// a recovery code.
///
/// ```text
/// Unknown         --the server lists them-->  Known
/// Unknown         --the server says no-->     Denied
/// Known           --one is let in or out-->   Known
/// any             --another page shows-->     Unknown
/// ```
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) enum Access {
    #[default]
    Unknown,
    Denied,
    Known(Vec<Device>),
}

/// How long a new invitation works. Every visit to the page starts with a day.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Life {
    Hour,
    #[default]
    Day,
    Week,
}

impl Life {
    pub(super) const ALL: [(Self, &'static str); 3] = [
        (Self::Hour, "1 hour"),
        (Self::Day, "1 day"),
        (Self::Week, "7 days"),
    ];

    pub(super) fn seconds(self) -> u32 {
        const HOUR: u32 = 3600;
        match self {
            Self::Hour => HOUR,
            Self::Day => 24 * HOUR,
            Self::Week => 7 * 24 * HOUR,
        }
    }
}

/// The server never lists this code again.
pub(super) struct Invite {
    pub(super) id: String,
    pub(super) code: String,
}

impl Private {
    pub(super) fn ticket(&self) -> u64 {
        self.ticket
    }

    fn page(&self) -> Page {
        match &self.content {
            Content::Nothing => Page::Other,
            Content::Add { .. } => Page::Add,
            Content::Invitations { group, .. } => Page::Invitations(group.clone()),
            Content::Blocks { .. } => Page::Account(AccountSection::Blocks),
            Content::Devices { .. } => Page::Account(AccountSection::Devices),
            Content::Recovery { .. } => Page::Account(AccountSection::Recovery),
        }
    }

    /// Follows the screen, every frame.
    pub(super) fn show(&mut self, page: Page) {
        if self.page() == page {
            return;
        }
        self.ticket += 1;
        let entry = String::new();
        self.content = match page {
            Page::Other => Content::Nothing,
            Page::Add => Content::Add {
                link: entry,
                wrong: false,
            },
            Page::Invitations(group) => Content::Invitations {
                group,
                life: Life::default(),
                fresh: None,
            },
            Page::Account(AccountSection::Blocks) => Content::Blocks {
                codes: None,
                names: Vec::new(),
                entry,
            },
            Page::Account(AccountSection::Devices) => Content::Devices {
                access: Access::Unknown,
                sheet: LinkSheet::default(),
                entry,
                leaving: false,
            },
            Page::Account(AccountSection::Recovery) => Content::Recovery {
                access: Access::Unknown,
                code: None,
                entry,
                shown: false,
            },
        };
    }

    /// The list or the code this page still needs. Only members have devices to
    /// list. For a recovery code only a device that was let into an account
    /// (`linked`) has to ask whether it may.
    pub(super) fn missing(&self, member: bool, linked: bool) -> Option<GroupCommand> {
        match &self.content {
            Content::Blocks { codes: None, .. } => Some(GroupCommand::ListBlocks),
            Content::Devices {
                access: Access::Unknown,
                ..
            } if member => Some(GroupCommand::ListDevices),
            Content::Devices { sheet, .. } if sheet.asking() => Some(GroupCommand::IssueDeviceLink),
            Content::Recovery {
                access: Access::Unknown,
                ..
            } if member && linked => Some(GroupCommand::ListDevices),
            _ => None,
        }
    }

    /// The server does not let this device see the devices of the account.
    pub(super) fn denied(&mut self, ticket: u64) {
        if ticket != self.ticket {
            return;
        }
        if let Content::Devices { access, .. } | Content::Recovery { access, .. } =
            &mut self.content
        {
            *access = Access::Denied;
        }
        self.close_sheet();
    }

    /// Without access to the account nobody can come in with a code either.
    pub(super) fn close_sheet(&mut self) {
        if let Some(sheet) = self.link_sheet() {
            *sheet = LinkSheet::default();
        }
    }

    /// The other devices, on the page that lists them.
    pub(super) fn devices(&self) -> &[Device] {
        match &self.content {
            Content::Devices {
                access: Access::Known(devices),
                ..
            } => devices,
            _ => &[],
        }
    }

    pub(super) fn link_sheet(&mut self) -> Option<&mut LinkSheet> {
        match &mut self.content {
            Content::Devices { sheet, .. } => Some(sheet),
            _ => None,
        }
    }

    pub(super) fn accept(&mut self, ticket: u64, reply: GroupReply) {
        if ticket != self.ticket {
            return;
        }
        match (&mut self.content, reply) {
            (
                Content::Blocks { codes, names, .. },
                GroupReply::Blocks {
                    codes: list,
                    names: shared,
                },
            ) => {
                *codes = Some(list);
                *names = shared.unwrap_or_default();
            }
            (
                Content::Devices { access, sheet, .. },
                GroupReply::Devices {
                    public_keys,
                    names,
                    link,
                },
            ) => {
                let devices = Device::list(public_keys, names);
                sheet.listed(&devices, link.as_ref());
                *access = Access::Known(devices);
            }
            (
                Content::Recovery { access, .. },
                GroupReply::Devices {
                    public_keys, names, ..
                },
            ) => {
                *access = Access::Known(Device::list(public_keys, names));
            }
            (Content::Recovery { code, .. }, GroupReply::RecoveryIssued { token }) => {
                *code = Some(token);
            }
            (
                Content::Invitations { group, fresh, .. },
                GroupReply::InviteCreated {
                    groups,
                    invite_id,
                    token,
                },
            ) if listed(&groups, group, &invite_id) => {
                *fresh = Some(Invite {
                    id: invite_id,
                    code: token,
                });
            }
            _ => {}
        }
    }

    /// Empties the field an accepted command came from. Text typed since is
    /// a new entry.
    pub(super) fn used(&mut self, command: &GroupCommand) {
        let (field, used) = match (&mut self.content, command) {
            (Content::Recovery { entry, .. }, GroupCommand::Recover { token }) => {
                let used = entry.trim() == token;
                (entry, used)
            }
            (Content::Blocks { entry, .. }, GroupCommand::Block { code }) => {
                let used = clarity_protocol::code::normalize(entry).as_ref() == Some(code);
                (entry, used)
            }
            _ => return,
        };
        if used {
            field.clear();
        }
    }

    pub(super) fn dismiss(&mut self) {
        match &mut self.content {
            Content::Invitations { fresh, .. } => *fresh = None,
            Content::Recovery { code, .. } => *code = None,
            _ => {}
        }
    }

    pub(super) fn reconcile(&mut self, groups: &[GroupSnapshot]) {
        if let Content::Invitations { group, fresh, .. } = &mut self.content
            && fresh
                .as_ref()
                .is_some_and(|invite| !listed(groups, group, &invite.id))
        {
            *fresh = None;
        }
    }
}

fn listed(groups: &[GroupSnapshot], group: &str, invite: &str) -> bool {
    groups
        .iter()
        .any(|g| g.id == group && g.invites.iter().any(|i| i.id == invite))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::groups::channel_notifications::tests::group as crew;

    const SECTIONS: [AccountSection; 3] = [
        AccountSection::Blocks,
        AccountSection::Devices,
        AccountSection::Recovery,
    ];

    fn open(page: Page) -> Private {
        let mut private = Private::default();
        private.show(page);
        private
    }

    fn invited() -> GroupSnapshot {
        let mut group = crew();
        group.invites.push(clarity_protocol::GroupInvite {
            id: "invite".into(),
            expires_at: 123,
        });
        group
    }

    fn created(group: GroupSnapshot) -> GroupReply {
        GroupReply::InviteCreated {
            groups: vec![group],
            invite_id: "invite".into(),
            token: "secret".into(),
        }
    }

    fn issued() -> GroupReply {
        GroupReply::RecoveryIssued {
            token: "secret".into(),
        }
    }

    fn code(private: &Private) -> Option<&str> {
        match &private.content {
            Content::Recovery { code, .. } => code.as_deref(),
            Content::Invitations { fresh, .. } => fresh.as_ref().map(|i| i.code.as_str()),
            _ => None,
        }
    }

    #[test]
    fn closing_a_page_drops_its_codes_and_the_answers_still_on_their_way() {
        let recovery = || Page::Account(AccountSection::Recovery);
        for next in [
            Page::Other,
            Page::Add,
            Page::Account(AccountSection::Devices),
        ] {
            let mut private = open(recovery());
            let ticket = private.ticket();
            private.accept(ticket, issued());
            let Content::Recovery { entry, .. } = &mut private.content else {
                panic!("the page is open");
            };
            entry.push_str("typed");
            private.show(recovery());
            assert_eq!(code(&private), Some("secret"), "still the same page");
            private.show(next);
            private.show(recovery());
            assert_eq!(code(&private), None);
            assert!(
                matches!(&private.content, Content::Recovery { entry, .. } if entry.is_empty())
            );
            private.accept(ticket, issued());
            assert_eq!(code(&private), None, "the first visit asked for it");
        }
    }

    #[test]
    fn only_the_page_that_asked_keeps_an_answer() {
        let answers = || {
            [
                GroupReply::Blocks {
                    codes: vec!["clr-ABCD-EFGH".into()],
                    names: None,
                },
                GroupReply::Devices {
                    public_keys: vec!["key".into()],
                    names: None,
                    link: None,
                },
                issued(),
            ]
        };
        for (i, section) in SECTIONS.into_iter().enumerate() {
            for (j, answer) in answers().into_iter().enumerate() {
                let mut private = open(Page::Account(section));
                private.accept(private.ticket(), answer);
                let kept = match &private.content {
                    Content::Blocks { codes, .. } => [codes.is_some(), false, false],
                    Content::Devices { access, .. } => [false, *access != Access::Unknown, false],
                    // It needs to know whether it may make a code.
                    Content::Recovery { access, code, .. } => {
                        [false, *access != Access::Unknown, code.is_some()]
                    }
                    _ => panic!("the page is open"),
                };
                let recovery = section == AccountSection::Recovery;
                assert_eq!(kept[j], i == j || recovery && j == 1, "{section:?} and {j}");
            }
        }
    }

    #[test]
    fn lists_are_asked_for_once_and_devices_only_by_members() {
        let mut blocks = open(Page::Account(AccountSection::Blocks));
        assert_eq!(blocks.missing(false, false), Some(GroupCommand::ListBlocks));
        let nobody = GroupReply::Blocks {
            codes: vec![],
            names: None,
        };
        blocks.accept(blocks.ticket(), nobody);
        assert_eq!(blocks.missing(true, true), None);
        assert_eq!(open(Page::Add).missing(true, true), None);
        let list = Some(GroupCommand::ListDevices);
        let devices = || open(Page::Account(AccountSection::Devices));
        for linked in [false, true] {
            assert_eq!(devices().missing(false, linked), None);
            assert_eq!(devices().missing(true, linked), list);
        }
        // A code is never asked for by itself, only whether this device may.
        let recovery = || open(Page::Account(AccountSection::Recovery));
        assert_eq!(recovery().missing(true, false), None);
        assert_eq!(recovery().missing(false, true), None);
        assert_eq!(recovery().missing(true, true), list);
        let keys = || GroupReply::Devices {
            public_keys: vec![],
            names: None,
            link: None,
        };
        for page in [devices, recovery] {
            let mut known = page();
            known.accept(known.ticket(), keys());
            assert_eq!(known.missing(true, true), None);
            let mut denied = page();
            denied.denied(denied.ticket());
            assert_eq!(denied.missing(true, true), None);
            // The answer to an earlier visit says nothing about this one.
            let (mut again, late) = (page(), denied.ticket());
            again.show(Page::Other);
            again.show(denied.page());
            again.denied(late);
            assert_eq!(again.missing(true, true), list);
        }
    }

    #[test]
    fn a_new_invitation_shows_its_code_until_it_is_gone_or_dismissed() {
        let page = || Page::Invitations("g".into());
        let fresh = || {
            let mut private = open(page());
            private.accept(private.ticket(), created(invited()));
            assert_eq!(code(&private), Some("secret"));
            private
        };
        let mut private = fresh();
        private.reconcile(&[invited()]);
        assert_eq!(code(&private), Some("secret"));
        private.reconcile(&[crew()]);
        assert_eq!(code(&private), None);
        let mut private = fresh();
        private.dismiss();
        assert_eq!(code(&private), None);
        let mut private = fresh();
        private.show(Page::Invitations("other".into()));
        assert_eq!(code(&private), None);
        private.accept(private.ticket(), created(invited()));
        assert_eq!(code(&private), None, "it belongs to another group");
    }

    #[test]
    fn a_visit_to_the_invitations_starts_with_a_day() {
        let page = || Page::Invitations("g".into());
        let mut private = open(page());
        for (life, label) in Life::ALL {
            let Content::Invitations { life: chosen, .. } = &mut private.content else {
                panic!("the page is open");
            };
            *chosen = life;
            private.accept(private.ticket(), created(invited()));
            let kept =
                matches!(&private.content, Content::Invitations { life: l, .. } if *l == life);
            assert!(kept, "{label} counts for the next one too");
        }
        private.show(Page::Other);
        private.show(page());
        let Content::Invitations { life, .. } = &private.content else {
            panic!("the page is open");
        };
        assert_eq!(*life, Life::Day);
        let seconds = Life::ALL.map(|(life, _)| life.seconds());
        assert_eq!(seconds, [3_600, 86_400, 604_800]);
    }

    #[test]
    fn a_code_for_a_device_is_asked_for_while_its_sheet_waits_and_no_longer() {
        let ask = Some(GroupCommand::IssueDeviceLink);
        let known = || GroupReply::Devices {
            public_keys: vec![],
            names: None,
            link: None,
        };
        let mut private = open(Page::Account(AccountSection::Devices));
        private.accept(private.ticket(), known());
        assert_eq!(private.missing(true, false), None);
        private.link_sheet().expect("on its page").open();
        assert_eq!(private.missing(true, false), ask);
        // The server doesn't let this device do that any more.
        private.denied(private.ticket());
        assert_eq!(private.missing(true, false), None);
        private.accept(private.ticket(), known());
        private.link_sheet().expect("on its page").open();
        assert_eq!(private.missing(true, false), ask);
        private.show(Page::Account(AccountSection::Recovery));
        assert!(private.link_sheet().is_none());
        private.show(Page::Account(AccountSection::Devices));
        private.accept(private.ticket(), known());
        assert_eq!(private.missing(true, false), None);
    }

    #[test]
    fn typed_text_clears_only_for_the_command_that_used_it() {
        let redeem = |token: &str| GroupCommand::Redeem {
            token: token.into(),
        };
        for (section, typed, command) in [
            (
                AccountSection::Blocks,
                "clr-abcd-efgh",
                GroupCommand::Block {
                    code: "clr-ABCD-EFGH".into(),
                },
            ),
            (
                AccountSection::Recovery,
                " secret ",
                GroupCommand::Recover {
                    token: "secret".into(),
                },
            ),
        ] {
            let mut private = open(Page::Account(section));
            let mut left = |command: Option<&GroupCommand>| {
                if let Some(command) = command {
                    private.used(command);
                }
                let (Content::Blocks { entry, .. } | Content::Recovery { entry, .. }) =
                    &mut private.content
                else {
                    panic!("the page is open");
                };
                if command.is_none() {
                    entry.push_str(typed);
                }
                entry.clone()
            };
            assert_eq!(left(None), typed);
            assert_eq!(left(Some(&redeem("invite"))), typed);
            assert_eq!(left(Some(&command)), "");
        }
    }
}
