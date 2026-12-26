//! What belongs to the groups account and not to one group: people you
//! blocked, your devices, and the way back when you lose them. These are
//! sections of the app's settings. The one for the devices is in
//! `group_devices.rs`.
use super::{
    AccountSection, Connection, Field as Entry, Focus, Groups, Task, block_target, direct,
    explanation,
    private::{Access, Content},
    question::wrong_entry,
    settings::{failure_row, nothing},
};
use crate::{
    icons::Icon,
    state::UNREACHABLE,
    theme::Palette,
    ui::{
        Button, Field, IconButton, Kind, Presence, SettingsGroup, SettingsRow, Tone, appeared,
        copy_code, goes_on, keyed, note, plain, select_all, settings_block, settings_row, skeleton,
        strong, submitted,
    },
};
use clarity_client::presence::{group_creator_key, group_public_key};
use clarity_identity::Store;
use clarity_protocol::{GroupCommand, code};
use egui::{Response, Ui};

/// The server keeps no more than this.
const BLOCK_LIMIT: usize = 64;

/// Whose groups this device uses on its server.
///
/// ```text
/// Own | Linked       --linked with a code-->                 Linked
/// Own                --a recovery code worked-->             Recovered
/// Linked             --the server lists its devices here-->  Recovered
/// Recovered          --the server refuses to-->              Linked
/// Linked | Recovered --"Use this device's own groups"-->     Own
/// any                --another server or identity-->         what this device used there
/// ```
///
/// Nothing but a recovery code brings a recovered account back, so the app asks
/// before it gives one up. Whoever was cut off while recovering enters the code
/// of the account instead. Only the server knows then that it is theirs, and it
/// lists the devices of an account for nobody else. No terminal state.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Account {
    /// Those of this device.
    #[default]
    Own,
    /// Those of the device with this key, which let this one in.
    Linked([u8; 32]),
    /// Those of an account that this device took over.
    Recovered([u8; 32]),
}

impl Account {
    /// The key to act for, unless it is the one of this device.
    pub(super) fn primary(self) -> Option<[u8; 32]> {
        match self {
            Self::Own => None,
            Self::Linked(key) | Self::Recovered(key) => Some(key),
        }
    }

    /// The server lists the devices of the account here, or refuses to.
    pub(super) fn looked_after(self, here: bool) -> Self {
        match (self, here) {
            (Self::Own, _) => Self::Own,
            (Self::Linked(key) | Self::Recovered(key), true) => Self::Recovered(key),
            (Self::Linked(key) | Self::Recovered(key), false) => Self::Linked(key),
        }
    }
}

/// How this device gets at groups on this server. Derived, never stored.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Standing {
    /// The first answer is on its way.
    Unknown,
    /// Nothing can be read or changed now, and why.
    Trouble(&'static str),
    /// It uses its own groups. Only a member can do anything for an account.
    Own { member: bool },
    /// It uses the groups of the device with this key.
    Linked([u8; 32]),
    /// It uses this account, which was recovered here.
    Recovered([u8; 32]),
    /// The device with this key doesn't let it in any more.
    Removed([u8; 32]),
    /// Its own account doesn't let it in any more.
    Retired,
}

impl Standing {
    /// `loaded` is whether there is a list of groups.
    fn of(connection: Connection, loaded: bool, account: Account, member: bool) -> Self {
        match (connection, account) {
            (Connection::Refused, account) => {
                account.primary().map_or(Self::Retired, Self::Removed)
            }
            (Connection::NotEnabled, _) => Self::Trouble("Groups are turned off on this server."),
            (Connection::BadAddress, _) => {
                Self::Trouble("Enter a valid address under Server and network first.")
            }
            (Connection::Retrying, _) if !loaded => Self::Trouble(UNREACHABLE),
            (Connection::Connecting, _) => Self::Unknown,
            (_, Account::Linked(key)) => Self::Linked(key),
            (_, Account::Recovered(key)) => Self::Recovered(key),
            (_, Account::Own) => Self::Own { member },
        }
    }

    /// Whether this device looks after the account that it uses.
    pub(super) fn manages(self) -> bool {
        matches!(self, Self::Own { .. } | Self::Recovered(_))
    }
}

impl Groups {
    /// One section, without the title of its page. It asks the server for
    /// what it shows, so it loads when it opens.
    pub fn account_section(
        &mut self,
        ui: &mut Ui,
        pal: &Palette,
        store: &Store,
        section: AccountSection,
    ) {
        let Some(identity) = &store.identity else {
            return;
        };
        let member = direct::has_membership(&self.roster(), &self.me);
        let standing = Standing::of(self.connection(), self.loaded(), self.account, member);
        // Its content exists from the next frame on.
        match (section, &self.private.content) {
            (AccountSection::Blocks, Content::Blocks { .. }) => {
                self.blocks(ui, pal, store, standing);
            }
            (AccountSection::Devices, Content::Devices { .. }) => {
                self.devices(ui, pal, identity, standing);
            }
            (AccountSection::Recovery, Content::Recovery { .. }) => {
                self.recovery(ui, pal, identity.public_key(), standing);
            }
            _ => {
                loading(ui, pal, Standing::Unknown);
                ui.ctx().request_repaint();
            }
        }
    }

    fn blocks(&mut self, ui: &mut Ui, pal: &Palette, store: &Store, standing: Standing) {
        let roster = self.roster();
        let listing = self.task(|c| *c == GroupCommand::ListBlocks);
        let Content::Blocks {
            codes,
            names: listed,
            entry,
        } = &mut self.private.content
        else {
            return;
        };
        let names = roster.names(store).with_listed(listed);
        let mut people: Option<Vec<(String, String)>> = codes.as_ref().map(|codes| {
            let row = |code: &String| (names.of(code).to_owned(), code.clone());
            codes.iter().map(row).collect()
        });
        if let Some(people) = &mut people {
            people.sort_by_cached_key(|(name, _)| name.to_lowercase());
        }
        let member = matches!(
            standing,
            Standing::Own { member: true } | Standing::Linked(_) | Standing::Recovered(_)
        );
        let (mut ask, mut again) = (None, false);
        SettingsGroup::new()
            .title("Blocked people")
            .note(
                "Blocking works both ways: no direct messages, online status, friend requests or \
                 room updates. You still see each other in groups you share, and guest links \
                 still work. A block stays when you leave your last group.",
            )
            .show(ui, pal, |ui| {
                for (name, code) in people.iter().flatten() {
                    keyed(ui, ("blocked", code), |ui| {
                        let row = SettingsRow::new(name).code(code);
                        let unblock = row.avatar(name, Presence::None).show(ui, pal, |ui| {
                            let unblock = Button::neutral("Unblock").about(name);
                            unblock.show(ui, pal).clicked()
                        });
                        if unblock {
                            ask = Some(GroupCommand::Unblock { code: code.clone() });
                        }
                    });
                }
                match &people {
                    Some(people) if people.len() >= BLOCK_LIMIT => {
                        let most = format!(
                            "You can block {BLOCK_LIMIT} people. Unblock somebody to block \
                             another one."
                        );
                        nothing(ui, pal, &most);
                    }
                    Some(people) => {
                        if people.is_empty() {
                            nothing(ui, pal, "You haven't blocked anybody.");
                        }
                        if member {
                            ask = ask
                                .take()
                                .or(block_somebody(ui, pal, &self.me, entry, people));
                        } else if matches!(standing, Standing::Own { .. }) {
                            let first = "To block somebody here, join a group or accept a direct \
                                         message first.";
                            nothing(ui, pal, first);
                        }
                    }
                    // Said below, with a way to try again.
                    None if matches!(listing, Task::Failed(_)) => {}
                    None => loading_rows(ui, pal, standing),
                }
                again = failure_row(ui, pal, listing, explanation);
            });
        if again {
            self.retry();
        }
        if let Some(command) = ask {
            self.ask_first(command);
        }
    }

    fn recovery(&mut self, ui: &mut Ui, pal: &Palette, own: [u8; 32], standing: Standing) {
        if matches!(standing, Standing::Unknown | Standing::Trouble(_)) {
            return loading(ui, pal, standing);
        }
        let account = group_creator_key(self.account.primary().unwrap_or(own));
        let listing = self.task(|c| *c == GroupCommand::ListDevices);
        let Content::Recovery {
            access,
            code,
            entry,
            shown,
        } = &mut self.private.content
        else {
            return;
        };
        if let Some(code) = code {
            // Nothing else on the page before these are safe.
            let [copy, saved] = fresh_code(ui, pal, code, &account);
            // The next step. The question that led here is gone.
            if appeared(&copy) {
                goes_on(&copy);
            }
            if saved.clicked() {
                if saved.has_focus() {
                    self.forms.focus = Focus::Back(Entry::Recovery);
                }
                self.private.dismiss();
            }
            return;
        }
        /// Whether this device may make a code, or why it can't.
        enum May {
            Yes,
            Unknown,
            No(&'static str),
        }
        let may = match (standing, &*access) {
            (Standing::Own { member: true } | Standing::Recovered(_), _) => May::Yes,
            (Standing::Own { .. }, _) => May::No(
                "There is nothing to bring back yet. Join a group or accept a direct message first.",
            ),
            (Standing::Linked(_), Access::Unknown) => May::Unknown,
            (Standing::Linked(_), _) => {
                May::No("Only the device these groups belong to can make one.")
            }
            _ => May::No("This device can't open its own groups any more."),
        };
        let (mut ask, mut again) = (None, false);
        SettingsGroup::new()
            .note(match may {
                May::Yes => "A new code replaces the last one at once. Each code works once.",
                _ => "",
            })
            .show(ui, pal, |ui| {
                let row = SettingsRow::new("Recovery code").icon(Icon::Key);
                match may {
                    May::Yes => {
                        let sub = "Keep one in a safe place, not on this device.";
                        let make = row.sub(sub).show(ui, pal, |ui| {
                            Button::neutral("Make a new code").show(ui, pal)
                        });
                        if self.forms.returned(&Entry::Recovery) {
                            goes_on(&make);
                        }
                        if make.clicked() {
                            ask = Some(GroupCommand::IssueRecovery);
                        }
                    }
                    May::Unknown => {
                        if !matches!(listing, Task::Failed(_)) {
                            settings_block(ui, pal, |ui| skeleton(ui, pal, 1));
                        }
                        again = failure_row(ui, pal, listing, explanation);
                    }
                    May::No(why) => row.sub(why).show(ui, pal, |_| {}),
                }
            });
        let mut found = None;
        if matches!(standing, Standing::Own { .. } | Standing::Retired) {
            // Whoever was cut off after the server took the recovery code has
            // the account already, and says which one it is.
            let account = group_public_key(entry).filter(|account| *account != own);
            let recover = GroupCommand::Recover {
                token: entry.trim().to_owned(),
            };
            // Until something else is typed.
            let wrong = match self.requests.task(|c| *c == recover) {
                Task::Failed(error) => wrong_entry(&recover, error),
                _ => None,
            };
            let empty = entry.trim().is_empty();
            SettingsGroup::new()
                .title("Recover an account here")
                .note(
                    "This device takes over the account. Its other devices lose access, and \
                     invitations it sent stop working. Your friends stay those of this device.",
                )
                .show(ui, pal, |ui| {
                    let mut field = Field::new("Recovery code you saved", entry)
                        .hint("Recovery code you saved")
                        .mono()
                        .limit(512)
                        .error(wrong);
                    if !*shown {
                        field = field.secret();
                    }
                    let row = SettingsRow::new("").icon(Icon::Key);
                    let (field, clicked) = row.edit(ui, pal, field, |ui| {
                        let (icon, label) = match shown {
                            true => (Icon::EyeOff, "Hide what you type"),
                            false => (Icon::Eye, "Show what you type"),
                        };
                        if IconButton::new(icon, label).show(ui, pal).clicked() {
                            *shown = !*shown;
                        }
                        let button = Button::neutral("Recover").enabled(!empty);
                        button.show(ui, pal).clicked()
                    });
                    if self.forms.opened(&Entry::Recovery) {
                        select_all(&field, entry);
                    }
                    if (clicked || submitted(ui, &field)) && !empty {
                        match account {
                            Some(_) => found = account,
                            None => ask = Some(recover),
                        }
                    }
                });
        } else {
            let sentence = "To recover another account here, go back to this device's own groups \
                            under Linked devices first.";
            note(ui, pal, Tone::Info, sentence);
        }
        if again {
            self.retry();
        }
        if let Some(command) = ask {
            self.ask_first(command);
        }
        if found.is_some() {
            self.use_account(found);
        }
    }
}

/// The last row of the people you blocked. Returns what to ask before it
/// happens.
fn block_somebody(
    ui: &mut Ui,
    pal: &Palette,
    me: &str,
    entry: &mut String,
    blocked: &[(String, String)],
) -> Option<GroupCommand> {
    let typed = code::normalize(entry);
    let wrong = typed.as_deref().and_then(|typed| {
        let known = blocked.iter().any(|(_, code)| code == typed);
        match typed == me {
            true => Some("That is your own code."),
            false => known.then_some("You already blocked them."),
        }
    });
    let target = block_target(me, entry).filter(|_| wrong.is_none());
    let field = Field::new("Friend code to block", entry)
        .hint("Friend code, like clr-ABCD-EFGH")
        .limit(48)
        .mono()
        .error(wrong);
    let mut row = SettingsRow::new("").icon(Icon::Plus);
    if !blocked.is_empty() {
        row = row.below_people();
    }
    let (field, clicked) = row.edit(ui, pal, field, |ui| {
        let block = Button::neutral("Block").enabled(target.is_some());
        block.show(ui, pal).clicked()
    });
    let used = clicked || submitted(ui, &field);
    target
        .filter(|_| used)
        .map(|code| GroupCommand::Block { code })
}

/// A new recovery code, which nobody can see again. Returns the button that
/// copies it, and the one that says it is safe.
fn fresh_code(ui: &mut Ui, pal: &Palette, code: &str, account: &str) -> [Response; 2] {
    SettingsGroup::new()
        .title("Save these now")
        .show(ui, pal, |ui| {
            let copy = settings_block(ui, pal, |ui| {
                ui.add(plain(strong("Recovery code", 13.5, pal.text_bright)));
                let copy = copy_code(ui, pal, "Copy recovery code", code, Kind::Primary);
                let sentence = "Anyone with this code can take over your account. It works once, \
                                and you won't see it here again.";
                note(ui, pal, Tone::Warning, sentence);
                copy
            });
            settings_block(ui, pal, |ui| {
                ui.add(plain(strong("Account code", 13.5, pal.text_bright)));
                copy_code(ui, pal, "Copy account code", account, Kind::Neutral);
                let sentence = "You need it only if recovering is cut off halfway. Enter it in \
                                place of the recovery code then.";
                note(ui, pal, Tone::Info, sentence);
            });
            let title = "Keep both somewhere safe and offline";
            let sub = "Clear your clipboard after you saved them.";
            let saved = settings_row(ui, pal, title, sub, |ui| {
                Button::neutral("I saved them").show(ui, pal)
            });
            [copy, saved]
        })
}

/// A page that has nothing to show yet, or can't.
pub(super) fn loading(ui: &mut Ui, pal: &Palette, standing: Standing) {
    SettingsGroup::new().show(ui, pal, |ui| loading_rows(ui, pal, standing));
}

pub(super) fn loading_rows(ui: &mut Ui, pal: &Palette, standing: Standing) {
    match standing {
        Standing::Trouble(why) => {
            let row = SettingsRow::new(why).icon(Icon::Warning);
            row.show(ui, pal, |_| {});
        }
        _ => settings_block(ui, pal, |ui| skeleton(ui, pal, 2)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn where_a_device_stands_follows_from_the_connection_and_the_account() {
        let key = [7; 32];
        let (linked, recovered) = (Account::Linked(key), Account::Recovered(key));
        let of = |connection, loaded, account| Standing::of(connection, loaded, account, true);
        for loaded in [false, true] {
            for account in [Account::Own, linked, recovered] {
                for connection in [Connection::NotEnabled, Connection::BadAddress] {
                    let standing = of(connection, loaded, account);
                    assert!(matches!(standing, Standing::Trouble(_)), "{connection:?}");
                }
            }
            for other in [linked, recovered] {
                let removed = of(Connection::Refused, loaded, other);
                assert_eq!(removed, Standing::Removed(key));
            }
            let own = of(Connection::Refused, loaded, Account::Own);
            assert_eq!(own, Standing::Retired);
        }
        let lost = of(Connection::Retrying, false, linked);
        assert!(matches!(lost, Standing::Trouble(_)));
        // What was there stays while Clarity tries again.
        for connection in [Connection::Ready, Connection::Retrying] {
            assert_eq!(of(connection, true, linked), Standing::Linked(key));
            assert_eq!(of(connection, true, recovered), Standing::Recovered(key));
            let own = of(connection, true, Account::Own);
            assert_eq!(own, Standing::Own { member: true });
        }
        for account in [Account::Own, linked, recovered] {
            let first = of(Connection::Connecting, false, account);
            assert_eq!(first, Standing::Unknown);
        }
    }

    #[test]
    fn the_server_says_which_device_looks_after_an_account() {
        let key = [7; 32];
        let (linked, recovered) = (Account::Linked(key), Account::Recovered(key));
        for other in [linked, recovered] {
            assert_eq!(other.primary(), Some(key));
            assert_eq!(other.looked_after(true), recovered);
            assert_eq!(other.looked_after(false), linked);
        }
        // It lists the devices of its own account, too.
        for here in [true, false] {
            assert_eq!(Account::Own.looked_after(here), Account::Own);
        }
        assert_eq!(Account::Own.primary(), None);
    }
}
