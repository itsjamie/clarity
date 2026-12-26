//! The column beside a group: its channels and who is in a call, or the
//! list of its settings while those are open.
use super::{
    Groups, Intent, Pane, Place, Section,
    lists::channel_mark,
    members::{SHOW_ME, listed_in, shows_me},
    new_channel,
    place::role,
};
use crate::{
    chrome::{sidebar_header, sidebar_note, sidebar_rows},
    icons::{self, Icon},
    names::Names,
    theme::Palette,
    ui::{
        IconButton, NavRow, Presence, Size, context_menu, menu, menu_check, menu_danger, menu_item,
        menu_separator, section, skeleton, status_icon, tooltip,
    },
};
use clarity_identity::Store;
use clarity_protocol::{ChannelKind, GroupChannel, GroupCommand, GroupRole, GroupSnapshot};
use egui::{Response, Ui};

use super::group_voice::{CallModel, Caller, Mic, OnAir, Phase, share_pill};

/// Somebody under a voice channel.
struct Present<'a> {
    code: &'a str,
    /// None when only being there is known.
    mic: Option<Mic>,
    on_air: OnAir,
}

/// Who is in a voice channel. The user comes first in their own call, and
/// everybody else has the order of the group. The call knows more about
/// people than the roster, but meets them a moment later and sorts them its
/// own way, so nobody appears, leaves or changes places twice.
fn present<'a>(
    group: &'a GroupSnapshot,
    channel: &GroupChannel,
    call: Option<&'a CallModel>,
    me: &'a str,
) -> Vec<Present<'a>> {
    let in_call = |who: &'a Caller| Present {
        code: &who.code,
        mic: Some(who.mic),
        on_air: who.screen.on_air(),
    };
    let people = call.map_or(&[][..], |call| &call.people);
    let mut everyone = Vec::from_iter(call.map(|call| Present {
        code: me,
        mic: Some(call.your_mic()),
        on_air: call.on_air,
    }));
    for member in &group.members {
        if call.is_some() && member.code == me {
            continue;
        }
        if let Some(who) = people.iter().find(|who| who.code == member.code) {
            everyone.push(in_call(who));
        } else if listed_in(member, &channel.id) {
            everyone.push(Present {
                code: &member.code,
                mic: None,
                on_air: OnAir::No,
            });
        }
    }
    // Nobody hears a call without being on the list.
    let member = |who: &Caller| group.members.iter().any(|m| m.code == who.code);
    everyone.extend(people.iter().filter(|who| !member(who)).map(in_call));
    everyone
}

impl Groups {
    /// Draws the open group's column, 240 wide. Clicks act at once.
    pub fn sidebar(&mut self, ui: &mut Ui, pal: &Palette, store: &Store) {
        let Some(id) = self.open_group_id().map(str::to_owned) else {
            return;
        };
        let roster = self.roster();
        let Some(group) = roster.group(&id) else {
            // Opened before the first list arrived.
            ui.add_space(16.0);
            return skeleton(ui, pal, 5);
        };
        if let Some(Place::Group {
            pane: Pane::Settings { section, .. },
            ..
        }) = self.place()
        {
            let section = *section;
            return self.settings_sections(ui, pal, group, section);
        }
        let header = NavRow::new(&group.name).id_salt(&group.id).status(|ui| {
            icons::show(ui, Icon::ChevronDown, 16.0, pal.text_muted);
        });
        let header = sidebar_header(ui, pal, header);
        menu(ui, pal, &header, |ui| {
            self.group_actions(ui, pal, group);
        });
        let names = roster.names(store);
        sidebar_rows(ui, ("channels", &id), |ui| {
            self.text_channels(ui, pal, group);
            ui.add_space(12.0);
            self.voice_channels(ui, pal, names, group);
        });
    }

    /// The menu behind a right click on the group's tile in the rail. True
    /// when it opened one of the group's pages.
    pub fn group_menu(&mut self, ui: &mut Ui, pal: &Palette, tile: &Response, id: &str) -> bool {
        let roster = self.roster();
        let mut moved = false;
        if let Some(group) = roster.group(id) {
            context_menu(ui, pal, tile, |ui| {
                moved = self.group_actions(ui, pal, group);
            });
        }
        moved
    }

    /// What can be done with a group. True when that opened a page.
    fn group_actions(&mut self, ui: &mut Ui, pal: &Palette, group: &GroupSnapshot) -> bool {
        let role = role(group, &self.me);
        let mut moved = false;
        if Section::Invitations.open_to(role)
            && menu_item(ui, pal, Some(Icon::PersonAdd), "Invite people").clicked()
        {
            self.invite(&group.id);
            moved = true;
        }
        if menu_item(ui, pal, Some(Icon::Settings), "Group settings").clicked() {
            self.open_group_settings(&group.id, Section::Overview);
            moved = true;
        }
        if menu_check(ui, pal, shows_me(group), SHOW_ME).clicked() {
            self.show_me(group, !shows_me(group));
        }
        // Owners give the group away first, which its settings explain.
        if role != GroupRole::Owner {
            menu_separator(ui, pal);
            if menu_danger(ui, pal, Some(Icon::Leave), "Leave group").clicked() {
                self.ask_first(GroupCommand::Leave {
                    group_id: group.id.clone(),
                });
            }
        }
        moved
    }

    /// The title of the channels of one kind. People who may change them get
    /// a button to add one, and a whole row for the first.
    fn channels_title(
        &mut self,
        ui: &mut Ui,
        pal: &Palette,
        group: &GroupSnapshot,
        (kind, none): (ChannelKind, bool),
    ) {
        let title = match kind {
            ChannelKind::Text => "Text channels",
            ChannelKind::Voice => "Voice channels",
        };
        let label = new_channel::title(kind);
        let adds = Section::Channels.open_to(role(group, &self.me));
        let mut add = false;
        section(ui, pal, title, |ui| {
            let button = IconButton::new(Icon::Plus, label).size(28.0);
            add = adds && !none && button.show(ui, pal).clicked();
        });
        if adds && none {
            let row = NavRow::new(label).icon(Icon::Plus).dimmed(true);
            add = row.show(ui, pal).clicked();
        }
        if add {
            self.add_channel(&group.id, kind == ChannelKind::Voice);
        }
    }

    fn text_channels(&mut self, ui: &mut Ui, pal: &Palette, group: &GroupSnapshot) {
        let none = super::place::texts(group).next().is_none();
        self.channels_title(ui, pal, group, (ChannelKind::Text, none));
        let mut open = None;
        for channel in super::place::texts(group) {
            let mark = channel_mark(channel);
            let here = self.place()
                == Some(&Place::Group {
                    group: group.id.clone(),
                    pane: Pane::Conversation(channel.id.clone()),
                });
            let draft = !here && self.has_draft(&group.id, &channel.id);
            let row = NavRow::new(&channel.name)
                .icon(Icon::Hash)
                .id_salt(&channel.id)
                .selected(here)
                .unread(mark.any())
                .badge(mark)
                .status(|ui| {
                    if draft {
                        status_icon(ui, pal, Icon::Pencil, "Draft", pal.text_dim);
                    }
                });
            if row.show(ui, pal).clicked() {
                open = Some(channel.id.clone());
            }
        }
        if let Some(channel) = open {
            self.open_channel(&group.id, &channel);
        }
    }

    fn voice_channels(&mut self, ui: &mut Ui, pal: &Palette, names: Names, group: &GroupSnapshot) {
        let mut channels = group
            .channels
            .iter()
            .filter(|channel| channel.kind == ChannelKind::Voice)
            .peekable();
        let none = channels.peek().is_none();
        let calls = group.voice_enabled == Some(true);
        if none && !(calls && Section::Channels.open_to(role(group, &self.me))) {
            return;
        }
        self.channels_title(ui, pal, group, (ChannelKind::Voice, none));
        if !calls {
            sidebar_note(ui, pal, "Calls aren't available on this server.");
        }
        let call = self.call();
        let me = self.me.clone();
        for channel in channels {
            let call = call
                .as_ref()
                .filter(|c| c.group == group.id && c.channel == channel.id);
            let mine = call.is_some();
            let shown = mine
                && matches!(
                    self.place(),
                    Some(Place::Group {
                        pane: Pane::Call,
                        ..
                    })
                );
            let joins = self.can_join_call(&group.id, &channel.id);
            let row = NavRow::new(&channel.name)
                .id_salt(&channel.id)
                .selected(shown);
            let row = match mine {
                true => row.icon_colored(Icon::Speaker, pal.green),
                false => row.icon(Icon::Speaker).dimmed(!joins),
            };
            let row = ui
                .add_enabled_ui(mine || joins, |ui| row.show(ui, pal))
                .inner;
            if row.clicked() && mine {
                self.open_call();
            } else if row.clicked() {
                // Joining may have to end something else first.
                self.intents.push(Intent::JoinCall {
                    group: group.id.clone(),
                    channel: channel.id.clone(),
                });
            }
            let joined = call.is_some_and(|c| c.phase != Phase::Joining);
            for who in present(group, channel, call, &me) {
                let name = names.of(who.code);
                let presence = match who.mic {
                    Some(Mic::Speaking) => Presence::Speaking,
                    _ => Presence::None,
                };
                let row = NavRow::new(name)
                    .avatar(name, presence)
                    .size(Size::Compact)
                    .indent(32.0)
                    // On the way in or out, as far as the user's call knows.
                    .dimmed(joined && who.mic.is_none())
                    .you(who.code == &*me)
                    .id_salt((&channel.id, who.code))
                    .status(|ui| {
                        share_pill(ui, pal, who.on_air);
                        if let Some((mic, icon)) = who.mic.and_then(|m| Some((m, m.icon()?))) {
                            status_icon(ui, pal, icon, mic.label(), pal.text_dim);
                        }
                    });
                let row = row.show(ui, pal);
                self.person_card(ui, pal, &row, names, group, who.code);
            }
        }
    }

    /// Like the list of the app's settings, with the way back in the same place.
    fn settings_sections(
        &mut self,
        ui: &mut Ui,
        pal: &Palette,
        group: &GroupSnapshot,
        current: Section,
    ) {
        let role = role(group, &self.me);
        let back = NavRow::new(&group.name)
            .icon(Icon::ArrowLeft)
            .id_salt("back");
        let back = sidebar_header(ui, pal, back);
        ui.ctx().accesskit_node_builder(back.id, |node| {
            node.set_label(format!("Back to {}", group.name));
        });
        let back = tooltip(back, pal, "Back", Some("Esc")).clicked();
        let mut open = None;
        sidebar_rows(ui, ("group settings", &group.id), |ui| {
            for section in Section::ALL.into_iter().filter(|s| s.open_to(role)) {
                let row = NavRow::new(section.label())
                    .icon(section.icon())
                    .selected(section == current);
                if row.show(ui, pal).clicked() {
                    open = Some(section);
                }
            }
        });
        if back {
            self.back();
        } else if let Some(section) = open {
            self.open_group_settings(&group.id, section);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::groups::demo;
    use crate::ui::testing::Bench;
    use clarity_protocol::GroupMember;

    fn group() -> GroupSnapshot {
        let member = |code: &str, blocked| GroupMember {
            code: code.into(),
            name: None,
            role: GroupRole::Member,
            online: true,
            blocked,
            voice_channel_id: Some("lounge".into()),
        };
        let channel = |id: &str, kind| GroupChannel {
            id: id.into(),
            name: id.into(),
            kind,
            unread: Some(2),
            mentions: None,
            alert_revision: None,
            activity: None,
            notification_mode: None,
        };
        GroupSnapshot {
            id: "id".into(),
            name: "Friends".into(),
            voice_enabled: Some(true),
            members: vec![member("visible", false), member("hidden", true)],
            channels: vec![
                channel("general", ChannelKind::Text),
                channel("plans", ChannelKind::Text),
                channel("lounge", ChannelKind::Voice),
            ],
            ..super::super::channel_notifications::tests::group()
        }
    }

    struct Shown {
        groups: Groups,
        profile: demo::Profile,
    }

    fn bench(roster: Vec<GroupSnapshot>) -> Bench<Shown> {
        let profile = demo::Profile::new("sidebar");
        let mut groups = Groups::connected(&profile, roster);
        groups.open_group("id");
        Bench::sized(
            egui::vec2(240.0, 600.0),
            Shown { groups, profile },
            |ui, shown| {
                let pal = Palette::clarity();
                shown.groups.sidebar(ui, &pal, &shown.profile);
            },
        )
    }

    fn conversation(id: &str) -> Place {
        Place::Group {
            group: "id".into(),
            pane: Pane::Conversation(id.into()),
        }
    }

    #[test]
    fn a_text_channel_opens_and_a_voice_channel_asks_the_app_to_join() {
        let mut bench = bench(vec![group()]);
        bench.click("plans");
        assert_eq!(bench.state.groups.place(), Some(&conversation("plans")));
        bench.click("lounge");
        // Whether something else has to end first is not for the sidebar.
        let wanted = Intent::JoinCall {
            group: "id".into(),
            channel: "lounge".into(),
        };
        assert_eq!(bench.state.groups.take_intents(), [wanted]);
        assert_eq!(bench.state.groups.place(), Some(&conversation("plans")));
        assert!(bench.state.groups.call().is_none());
    }

    #[test]
    fn only_a_voice_channel_of_a_group_with_calls_can_be_joined() {
        let mut bench = bench(vec![group()]);
        let groups = &bench.state.groups;
        assert!(groups.can_join_call("id", "lounge"));
        assert!(!groups.can_join_call("id", "general"));
        assert!(!groups.can_join_call("other", "lounge"));
        let silent = GroupSnapshot {
            voice_enabled: Some(false),
            ..group()
        };
        bench.state.groups.push_roster(vec![silent]);
        assert!(!bench.state.groups.can_join_call("id", "lounge"));
        bench.click("lounge");
        assert!(bench.state.groups.take_intents().is_empty());
        assert!(bench.has("Calls aren't available on this server."));
    }

    #[test]
    fn the_sidebar_stays_usable_while_a_command_runs() {
        let mut bench = bench(vec![group()]);
        for command in [
            GroupCommand::List,
            GroupCommand::Leave {
                group_id: "id".into(),
            },
        ] {
            bench.state.groups.issue(command);
            bench.state.groups.deliver();
            assert!(bench.state.groups.busy());
            bench.click("plans");
            assert_eq!(bench.state.groups.place(), Some(&conversation("plans")));
            bench.click("general");
            assert_eq!(bench.state.groups.place(), Some(&conversation("general")));
            bench
                .state
                .groups
                .answer(Err(clarity_protocol::GroupError::Conflict));
        }
    }

    #[test]
    fn blocked_people_stay_out_of_the_call_list_and_a_new_account_starts_empty() {
        let mut bench = bench(vec![group()]);
        bench.step(vec![]);
        assert!(bench.has("visible"));
        assert!(!bench.has("hidden"));
        bench.state.groups.use_account(Some([2; 32]));
        bench.step(vec![]);
        assert!(!bench.has("visible"));
        assert!(!bench.has("general"));
        assert!(bench.state.groups.tiles().is_empty());
    }

    #[test]
    fn only_one_groups_channels_are_listed() {
        let mut other = group();
        other.id = "another".into();
        other.channels.truncate(1);
        other.channels[0].name = "different".into();
        let mut bench = bench(vec![group(), other]);
        bench.step(vec![]);
        assert!(bench.has("general"));
        assert!(!bench.has("different"));
        bench.state.groups.open_group("another");
        bench.step(vec![]);
        assert!(bench.has("different"));
        assert!(!bench.has("general"));
        assert_eq!(bench.state.groups.tiles().len(), 2);
    }
}
