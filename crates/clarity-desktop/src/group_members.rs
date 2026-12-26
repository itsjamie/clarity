//! Who is in a group, and what you may do with each of them. The same rows
//! and the same card stand beside a conversation and in the group's settings.
use super::{BOTH_AGREE, Connection, Groups, Intent, Messaging, ROOMY, place::role};
use crate::{
    icons::Icon,
    names::Names,
    theme::Palette,
    ui::{
        Button, IconButton, NavRow, Presence, Tone, avatar_with, close_layer, copy_text, keyed,
        leads, menu, menu_danger, menu_item, menu_separator, note, plain, popover, section,
        status_icon, strong, switch_row, text,
    },
};
use clarity_protocol::{DirectState, GroupCommand, GroupMember, GroupRole, GroupSnapshot};
use egui::Ui;

/// Beside a conversation.
pub(super) const WIDTH: f32 = 240.0;

pub(super) fn listed_in(member: &GroupMember, channel: &str) -> bool {
    visible_online(member) && member.voice_channel_id.as_deref() == Some(channel)
}

pub(super) fn visible_online(member: &GroupMember) -> bool {
    member.online && !member.blocked
}

pub(super) fn role_name(role: GroupRole) -> &'static str {
    match role {
        GroupRole::Owner => "Owner",
        GroupRole::Moderator => "Moderator",
        GroupRole::Member => "Member",
    }
}

/// What the account may do about somebody else in the group. The server
/// decides, this only keeps useless buttons away.
#[derive(Debug, PartialEq, Eq)]
struct Powers {
    /// Change their role, or give them the group.
    roles: bool,
    /// Remove and ban them.
    remove: bool,
}

fn powers(me: GroupRole, them: GroupRole) -> Powers {
    Powers {
        roles: me == GroupRole::Owner,
        remove: me == GroupRole::Owner || (me == GroupRole::Moderator && them == GroupRole::Member),
    }
}

/// The one question about being seen. The settings of a group split it in two.
pub(super) const SHOW_ME: &str = "Show when I'm online or in a call";
const HIDDEN: &str = "Others see you as offline.";

/// Members see both that this device is online and which call it is in.
pub(super) fn shows_me(group: &GroupSnapshot) -> bool {
    let calls = group.voice_enabled == Some(true);
    group.show_presence && (!calls || group.show_voice == Some(true))
}

pub(super) fn presence_of(command: &GroupCommand, group: &GroupSnapshot) -> bool {
    matches!(command, GroupCommand::SetPresence { group_id, .. } if *group_id == group.id)
}

/// Nobody else can tell that you are here. Another device of yours may
/// still show you.
fn hidden(member: &GroupMember, me: &str, group: &GroupSnapshot) -> bool {
    member.code == me && !group.show_presence && !member.online
}

impl Groups {
    /// What to show beside somebody's name. You are always online to yourself,
    /// and somebody you blocked never is. Without the server nobody knows.
    pub(super) fn presence(&self, member: &GroupMember) -> Presence {
        match self.connection() {
            Connection::Ready if member.code == *self.me || visible_online(member) => {
                Presence::Online
            }
            Connection::Ready => Presence::Offline,
            _ => Presence::None,
        }
    }

    /// Lets the members of a group see this device, or hides it from them.
    pub(super) fn show_me(&mut self, group: &GroupSnapshot, visible: bool) {
        self.issue(GroupCommand::SetPresence {
            group_id: group.id.clone(),
            visible,
            include_voice: Some(visible),
        });
    }

    /// The button in the header of a conversation.
    pub(super) fn members_toggle(&mut self, ui: &mut Ui, pal: &Palette) {
        let open = self.members_open(ui);
        let button = IconButton::new(Icon::People, "Members").pressed(open);
        if button.show(ui, pal).clicked() {
            self.panels.members = Some(!open);
        }
    }

    /// Whether the members show beside a channel.
    pub(super) fn members_open(&self, ui: &Ui) -> bool {
        let wide = || ui.ctx().content_rect().width() >= ROOMY;
        self.panels.members.unwrap_or_else(wide)
    }

    /// The content of a panel with everybody in it.
    pub(super) fn member_list(
        &mut self,
        ui: &mut Ui,
        pal: &Palette,
        names: Names,
        group: &GroupSnapshot,
    ) {
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                egui::Frame::NONE
                    .inner_margin(egui::Margin::symmetric(8, 12))
                    .show(ui, |ui| self.member_rows(ui, pal, names, group));
            });
    }

    /// Everybody, with a card behind each row.
    pub(super) fn member_rows(
        &mut self,
        ui: &mut Ui,
        pal: &Palette,
        names: Names,
        group: &GroupSnapshot,
    ) {
        let mut everyone: Vec<_> = group.members.iter().collect();
        everyone.sort_by_cached_key(|member| names.of(&member.code).to_lowercase());
        ui.spacing_mut().item_spacing.y = 2.0;
        for (label, presence) in [
            ("Online", Presence::Online),
            ("Offline", Presence::Offline),
            // Nobody knows more about any of them.
            ("Everyone", Presence::None),
        ] {
            let members = everyone.iter().copied();
            let members: Vec<_> = members.filter(|m| self.presence(m) == presence).collect();
            if members.is_empty() {
                continue;
            }
            section(ui, pal, &format!("{label}, {}", members.len()), |_| {});
            for member in members {
                self.member_row(ui, pal, names, group, (member, presence));
            }
            ui.add_space(8.0);
        }
    }

    fn member_row(
        &mut self,
        ui: &mut Ui,
        pal: &Palette,
        names: Names,
        group: &GroupSnapshot,
        (member, presence): (&GroupMember, Presence),
    ) {
        let call = group
            .channels
            .iter()
            .find(|channel| listed_in(member, &channel.id));
        let name = names.of(&member.code);
        let row = NavRow::new(name)
            .avatar(name, presence)
            .you(member.code == *self.me)
            .dimmed(presence == Presence::Offline)
            .id_salt(&member.code)
            .status(|ui| {
                if presence != Presence::None && hidden(member, &self.me, group) {
                    status_icon(ui, pal, Icon::EyeOff, HIDDEN, pal.text_dim);
                }
                if let Some(channel) = call {
                    let label = format!("In {}", channel.name);
                    status_icon(ui, pal, Icon::Speaker, &label, pal.green);
                }
                match member.role {
                    GroupRole::Owner => {
                        status_icon(ui, pal, Icon::Crown, "Owner", pal.text_dim);
                    }
                    GroupRole::Moderator => {
                        status_icon(ui, pal, Icon::Shield, "Moderator", pal.text_dim);
                    }
                    GroupRole::Member => {}
                }
            })
            .show(ui, pal);
        self.person_card(ui, pal, &row, names, group, &member.code);
    }

    /// The card of somebody in this group, which `trigger` opens. Everything
    /// that stands for a person opens this one. Call it every frame, right
    /// after the trigger.
    pub(super) fn person_card(
        &mut self,
        ui: &mut Ui,
        pal: &Palette,
        trigger: &egui::Response,
        names: Names,
        group: &GroupSnapshot,
        code: &str,
    ) {
        // Somebody who left the group can still be in its call for a moment.
        if let Some(member) = group.members.iter().find(|member| member.code == code) {
            popover(ui, pal, trigger, 300.0, |ui| {
                self.profile_card(ui, pal, names, group, member);
            });
        }
    }

    fn profile_card(
        &mut self,
        ui: &mut Ui,
        pal: &Palette,
        names: Names,
        group: &GroupSnapshot,
        member: &GroupMember,
    ) {
        let name = names.of(&member.code);
        let you = member.code == *self.me;
        let presence = self.presence(member);
        ui.spacing_mut().item_spacing.y = 10.0;
        ui.horizontal(|ui| {
            avatar_with(ui, pal, 40.0, name, presence);
            if !you {
                const MORE: f32 = 32.0;
                let apart = ui.spacing().item_spacing.x;
                let room = egui::vec2(ui.available_width() - MORE - apart, 40.0);
                ui.allocate_ui_with_layout(room, egui::Layout::top_down(egui::Align::Min), |ui| {
                    ui.set_width(room.x);
                    title(ui, pal, name, member.role);
                });
                let more = IconButton::new(Icon::More, "More").size(MORE).show(ui, pal);
                menu(ui, pal, &more, |ui| {
                    self.member_menu(ui, pal, names, group, member);
                });
            } else {
                ui.vertical(|ui| title(ui, pal, name, member.role));
            }
        });
        let copy = copy_text(ui, pal, "Copy friend code", &member.code);
        if you {
            let sub = if presence != Presence::None && hidden(member, &self.me, group) {
                HIDDEN
            } else {
                ""
            };
            if switch_row(ui, pal, shows_me(group), SHOW_ME, sub) {
                self.show_me(group, !shows_me(group));
            }
            self.show_task(ui, pal, |c| presence_of(c, group));
            return;
        }
        if member.blocked {
            note(ui, pal, Tone::Info, "You blocked this person.");
            let unblock = Button::neutral("Unblock").full_width();
            if leads(unblock.show(ui, pal)).clicked() {
                self.ask_first(GroupCommand::Unblock {
                    code: member.code.clone(),
                });
                close_layer(ui);
            }
            return;
        }
        self.call_controls(ui, pal, name, &member.code);
        self.message_button(ui, pal, names, &member.code);
        if !names.is_contact(&member.code) {
            let add = Button::neutral("Add friend").icon(Icon::PersonAdd);
            let add = keyed(ui, "add friend", |ui| add.full_width().show(ui, pal));
            if leads(add).clicked() {
                self.intents.push(Intent::AddFriend(member.code.clone()));
            }
        }
        // For a card without any of these. It never starts at the menu.
        leads(copy);
    }

    /// Opens the direct message with somebody, or asks for one.
    fn message_button(&mut self, ui: &mut Ui, pal: &Palette, names: Names, code: &str) {
        let show = |ui: &mut Ui, label, busy| {
            let button = Button::primary(label).icon(Icon::Chat).full_width();
            leads(keyed(ui, "message", |ui| button.busy(busy).show(ui, pal)))
        };
        match self.messaging(code) {
            Messaging::Open {
                state: DirectState::Outgoing,
                ..
            } => {
                let sentence = format!("Waiting for {} to accept.", names.of(code));
                note(ui, pal, Tone::Info, &sentence);
            }
            Messaging::Open { id, state } => {
                let label = match state {
                    DirectState::Incoming => "Answer request",
                    _ => "Message",
                };
                if show(ui, label, false).clicked() {
                    self.open_direct(&id);
                    close_layer(ui);
                }
            }
            Messaging::Ask(command) => {
                let task = self.task(|c| *c == command);
                if show(ui, "Message", task.running()).clicked() {
                    self.issue(command.clone());
                } else if !task.running() {
                    self.show_task(ui, pal, |c| *c == command);
                }
                note(ui, pal, Tone::Info, BOTH_AGREE);
            }
            Messaging::Nowhere => {}
        }
    }

    /// There is something in the menu of this person.
    pub(super) fn has_menu(&self, group: &GroupSnapshot, member: &GroupMember) -> bool {
        let powers = powers(role(group, &self.me), member.role);
        member.code != *self.me && (powers.roles || powers.remove || !member.blocked)
    }

    /// Moderation and blocking. Each of them asks first.
    pub(super) fn member_menu(
        &mut self,
        ui: &mut Ui,
        pal: &Palette,
        names: Names,
        group: &GroupSnapshot,
        member: &GroupMember,
    ) {
        let powers = powers(role(group, &self.me), member.role);
        let (group_id, code) = (group.id.clone(), member.code.clone());
        let mut ask = None;
        if powers.roles {
            let (label, role) = match member.role {
                GroupRole::Moderator => ("Remove as moderator", GroupRole::Member),
                _ => ("Make moderator", GroupRole::Moderator),
            };
            if menu_item(ui, pal, Some(Icon::Shield), label).clicked() {
                ask = Some(GroupCommand::SetRole {
                    group_id: group_id.clone(),
                    code: code.clone(),
                    role,
                });
            }
            if menu_item(ui, pal, Some(Icon::Crown), "Give ownership").clicked() {
                ask = Some(GroupCommand::Transfer {
                    group_id: group_id.clone(),
                    code: code.clone(),
                });
            }
            menu_separator(ui, pal);
        }
        if powers.remove {
            if menu_danger(ui, pal, Some(Icon::PersonRemove), "Remove from group").clicked() {
                ask = Some(GroupCommand::Kick {
                    group_id: group_id.clone(),
                    code: code.clone(),
                });
            }
            if menu_danger(ui, pal, Some(Icon::Ban), "Ban from group").clicked() {
                ask = Some(GroupCommand::Ban {
                    group_id,
                    code: code.clone(),
                });
            }
        }
        if !member.blocked {
            let label = format!("Block {}", names.of(&member.code));
            if menu_danger(ui, pal, Some(Icon::EyeOff), &label).clicked() {
                ask = Some(GroupCommand::Block { code });
            }
        }
        if let Some(command) = ask {
            self.ask_first(command);
            close_layer(ui);
        }
    }
}

fn title(ui: &mut Ui, pal: &Palette, name: &str, role: GroupRole) {
    ui.spacing_mut().item_spacing.y = 2.0;
    ui.add(plain(strong(name, 15.0, pal.text_bright)).truncate());
    ui.add(plain(text(role_name(role), 12.5, pal.text_muted)));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{groups::demo::Profile, ui::testing::Bench};
    use egui::accesskit::Role;

    fn entry(code: &str, online: bool, blocked: bool) -> GroupMember {
        GroupMember {
            code: code.into(),
            name: None,
            role: GroupRole::Member,
            online,
            voice_channel_id: Some("lounge".into()),
            blocked,
        }
    }

    #[test]
    fn members_stand_under_what_is_known_about_them_by_name() {
        let profile = Profile::new("members");
        let me = profile.code();
        let mut group = crate::groups::channel_notifications::tests::group();
        group.members = vec![
            entry("zoe", true, false),
            // You blocked them, so you don't see that they are here.
            entry("hidden", true, true),
            // You see yourself, although nobody else does.
            entry(&me, false, false),
            entry("away", false, false),
            entry("Ann", true, false),
        ];
        let groups = Groups::connected(&profile, vec![group.clone()]);
        let contacts = clarity_identity::Contacts::default();
        let mut bench = Bench::new(groups, move |ui, groups| {
            let names = Names::new(&contacts, &[]);
            groups.member_rows(ui, &Palette::clarity(), names, &group);
        });
        let you = format!("{me} (you)");
        let listed = |bench: &Bench<Groups>| -> Vec<String> {
            let rows = bench.seen();
            let rows = rows.filter(|seen| matches!(seen.role, Role::Heading | Role::Button));
            rows.map(|seen| seen.name.clone()).collect()
        };
        let known = [
            "Online, 3",
            "Ann",
            &you,
            "zoe",
            "Offline, 2",
            "away",
            "hidden",
        ];
        assert_eq!(listed(&bench), known);
        bench.state.lose_connection(std::time::Instant::now());
        bench.step(vec![]);
        let nothing = ["Everyone, 5", "Ann", "away", &you, "hidden", "zoe"];
        assert_eq!(listed(&bench), nothing);
    }

    #[test]
    fn you_are_hidden_only_while_no_device_of_yours_shows_you() {
        let profile = Profile::new("hidden");
        let mut group = crate::groups::demo::roster(&profile.code()).remove(0);
        let me = profile.code();
        let at = group.members.iter().position(|m| m.code == me).unwrap();
        for (shown, online, expected) in [
            (false, false, true),
            (false, true, false),
            (true, false, false),
            (true, true, false),
        ] {
            group.show_presence = shown;
            group.members[at].online = online;
            assert_eq!(hidden(&group.members[at], &me, &group), expected);
            assert!(!hidden(&group.members[at], "somebody else", &group));
        }
        // One switch stands for both choices, wherever the server has calls.
        for (calls, voice, both) in [
            (Some(true), Some(true), true),
            (Some(true), Some(false), false),
            (None, Some(false), true),
        ] {
            group.show_presence = true;
            group.voice_enabled = calls;
            group.show_voice = voice;
            assert_eq!(shows_me(&group), both);
        }
        group.show_presence = false;
        assert!(!shows_me(&group));
    }

    #[test]
    fn roster_counts_only_visible_online_members() {
        let shown = entry("shown", true, false);
        assert!(listed_in(&shown, "lounge"));
        assert!(!listed_in(&shown, "study"));
        for other in [entry("away", false, false), entry("hidden", true, true)] {
            assert!(!listed_in(&other, "lounge"));
            assert!(!visible_online(&other));
        }
    }

    #[test]
    fn moderators_only_act_on_people_without_a_role() {
        use GroupRole::{Member, Moderator, Owner};
        let may = |me, them| {
            let powers = powers(me, them);
            (powers.roles, powers.remove)
        };
        assert_eq!(may(Owner, Member), (true, true));
        assert_eq!(may(Owner, Moderator), (true, true));
        assert_eq!(may(Moderator, Member), (false, true));
        assert_eq!(may(Moderator, Moderator), (false, false));
        assert_eq!(may(Moderator, Owner), (false, false));
        assert_eq!(may(Member, Member), (false, false));
    }
}
