//! One group's settings, one section at a time. The sections are listed in
//! the sidebar, see `group_sidebar.rs`.
use super::{
    Field, Focus, Groups, Section, Task, explanation,
    members::{presence_of, role_name},
    new_channel,
    place::role,
    private::{Content, Life},
    worth_retrying,
};
use crate::{
    dates,
    icons::Icon,
    names::Names,
    page::page_column,
    pasted::origin,
    theme::Palette,
    ui::{
        self, Button, IconButton, Kind, Presence, Select, SettingsGroup, SettingsRow, appeared,
        copy_field, heard, keyed, menu, plain, segmented, select_all, settings_block,
        settings_group, settings_row, settings_switch, submitted, tag, text, wrapped,
    },
};
use clarity_protocol::{
    ChannelKind, GroupChannel, GroupCommand, GroupError, GroupRole, GroupSnapshot,
    MAX_GROUP_NAME_CHARS,
};
use egui::{Response, Ui};

impl Groups {
    pub(super) fn settings_page(
        &mut self,
        ui: &mut Ui,
        pal: &Palette,
        names: Names,
        group: &GroupSnapshot,
        section: Section,
    ) {
        let role = role(group, &self.me);
        let about = sub(section, self.links);
        page_column(ui, pal, section.label(), about, |ui| match section {
            Section::Overview => self.overview(ui, pal, group, role),
            Section::Channels => self.channels(ui, pal, group),
            Section::Members => self.members(ui, pal, names, group),
            Section::Invitations => self.invitations(ui, pal, group),
            Section::Banned => self.banned(ui, pal, names, group),
            Section::Danger => self.danger(ui, pal, names, group, role),
        });
    }

    fn overview(&mut self, ui: &mut Ui, pal: &Palette, group: &GroupSnapshot, role: GroupRole) {
        settings_group(ui, pal, None, |ui| {
            let row = SettingsRow::new(&group.name).avatar(&group.name, Presence::None);
            let rename = |name: String| GroupCommand::Rename {
                group_id: group.id.clone(),
                name,
            };
            self.name_row(ui, pal, (group, Field::Group), row, rename, |ui| {
                (role == GroupRole::Owner).then(|| Button::neutral("Rename").show(ui, pal))
            });
            let may = match role {
                GroupRole::Owner => "You can change everything here.",
                GroupRole::Moderator => {
                    "You can change channels, invite people, and remove or ban members."
                }
                GroupRole::Member => "The owner and the moderators look after the group.",
            };
            settings_row(ui, pal, "Your role", may, |ui| {
                value(ui, pal, role_name(role));
            });
            let (calls, sub) = match group.voice_enabled {
                Some(true) => ("Available", ""),
                _ => ("Not available", "Whoever runs the server can turn them on."),
            };
            settings_row(ui, pal, "Calls", sub, |ui| value(ui, pal, calls));
        });
        // Only the server keeps this choice, so a failed change never looks
        // as if it had worked.
        let mut change = None;
        let task = self.task(|c| presence_of(c, group));
        let mut again = false;
        SettingsGroup::new()
            .title("What others see")
            .note("You are online for as long as Clarity Share runs. Your other devices have their own choice.")
            .busy(task.running())
            .show(ui, pal, |ui| {
                let sub = "People in this group see when you are online on this device.";
                let shown = group.show_presence;
                if let Some(visible) = settings_switch(ui, pal, "Show me as online", sub, shown) {
                    change = Some((visible, None));
                }
                if let Some(listed) = group.show_voice
                    && group.voice_enabled == Some(true)
                {
                    let sub = "People in the same call always see you.";
                    let name = "Show which call I'm in";
                    if let Some(listed) = settings_switch(ui, pal, name, sub, listed) {
                        change = Some((true, Some(listed)));
                    }
                }
                again = failure_row(ui, pal, task, explanation);
            });
        if again {
            self.retry();
        }
        if let Some((visible, include_voice)) = change {
            self.issue(GroupCommand::SetPresence {
                group_id: group.id.clone(),
                visible,
                include_voice,
            });
        }
    }

    /// A row whose title can be typed over in its place. Enter or Save sends
    /// the new name, and the field stays until the server has it. `tools` is
    /// what the row ends with otherwise. It returns the button that starts.
    fn name_row(
        &mut self,
        ui: &mut Ui,
        pal: &Palette,
        (group, field): (&GroupSnapshot, Field),
        row: SettingsRow,
        rename: impl Fn(String) -> GroupCommand,
        tools: impl FnOnce(&mut Ui) -> Option<Response>,
    ) {
        let key = (group.id.clone(), field.clone());
        let Some(mut name) = self.forms.names.remove(&key) else {
            let Some(edit) = row.show(ui, pal, tools) else {
                return;
            };
            if self.forms.returned(&field) {
                edit.request_focus();
            }
            if edit.clicked() {
                self.dismiss_failure();
                self.forms.names.insert(key, row.title().to_owned());
                self.forms.focus = Focus::Into(field);
            }
            return;
        };
        let chosen = name.trim().to_owned();
        let command = rename(chosen.clone());
        let task = self.task(|c| *c == command);
        let typed = ui::Field::new("Name", &mut name)
            .limit(MAX_GROUP_NAME_CHARS)
            .error(task.error().map(new_channel::trouble));
        let (typed, [save, cancel]) = row.edit(ui, pal, typed, |ui| {
            let save = Button::primary("Save")
                .busy(task.running())
                .enabled(!chosen.is_empty());
            [save.show(ui, pal), Button::ghost("Cancel").show(ui, pal)]
        });
        if self.forms.opened(&field) {
            select_all(&typed, &name);
        }
        let entered = submitted(ui, &typed);
        let focused = [&typed, &save, &cancel].iter().any(|r| r.has_focus());
        self.forms.drawn(&field, focused);
        self.forms.names.insert(key.clone(), name);
        let saves = (entered || save.clicked()) && !chosen.is_empty() && !task.running();
        if cancel.clicked() || saves && chosen == row.title() {
            self.forms.close(&key);
        } else if saves {
            self.issue(command);
        }
    }

    fn channels(&mut self, ui: &mut Ui, pal: &Palette, group: &GroupSnapshot) {
        for (voice, title) in [(false, "Text channels"), (true, "Voice channels")] {
            let note = match voice && group.voice_enabled != Some(true) {
                true => "Calls aren't available on this server, so nobody can join these yet.",
                false => "",
            };
            SettingsGroup::new()
                .title(title)
                .note(note)
                .show(ui, pal, |ui| {
                    let all = group.channels.iter();
                    for channel in all.filter(|c| (c.kind == ChannelKind::Voice) == voice) {
                        keyed(ui, ("channel", &channel.id), |ui| {
                            self.channel_row(ui, pal, group, channel);
                        });
                    }
                    self.new_channel(ui, pal, group, voice);
                });
        }
    }

    fn channel_row(
        &mut self,
        ui: &mut Ui,
        pal: &Palette,
        group: &GroupSnapshot,
        channel: &GroupChannel,
    ) {
        let icon = match channel.kind {
            ChannelKind::Text => Icon::Hash,
            ChannelKind::Voice => Icon::Speaker,
        };
        let row = SettingsRow::new(&channel.name).icon(icon);
        let field = Field::Channel(channel.id.clone());
        let rename = |name: String| GroupCommand::RenameChannel {
            group_id: group.id.clone(),
            channel_id: channel.id.clone(),
            name,
        };
        let mut delete = false;
        self.name_row(ui, pal, (group, field), row, rename, |ui| {
            let label = format!("Rename {}", channel.name);
            let edit = IconButton::new(Icon::Pencil, &label).show(ui, pal);
            let label = format!("Delete {}", channel.name);
            let button = IconButton::new(Icon::Trash, &label);
            delete = button.show(ui, pal).clicked();
            Some(edit)
        });
        if delete {
            self.ask_first(GroupCommand::DeleteChannel {
                group_id: group.id.clone(),
                channel_id: channel.id.clone(),
            });
        }
    }

    /// The last row of the channels of one kind. The cursor stays in it, so
    /// that the next name can follow.
    fn new_channel(&mut self, ui: &mut Ui, pal: &Palette, group: &GroupSnapshot, voice: bool) {
        let field = Field::NewChannel { voice };
        let key = (group.id.clone(), field.clone());
        let mut name = self.forms.names.remove(&key).unwrap_or_default();
        let chosen = name.trim().to_owned();
        let kind = match voice {
            true => ChannelKind::Voice,
            false => ChannelKind::Text,
        };
        let command = GroupCommand::CreateChannel {
            group_id: group.id.clone(),
            name: chosen.clone(),
            kind,
        };
        let task = self.task(|c| *c == command);
        let label = new_channel::title(kind);
        let typed = ui::Field::new(label, &mut name)
            .hint(label)
            .limit(MAX_GROUP_NAME_CHARS)
            .error(task.error().map(new_channel::trouble));
        let row = SettingsRow::new("").icon(Icon::Plus);
        let (typed, add) = row.edit(ui, pal, typed, |ui| {
            let add = Button::neutral("Add")
                .busy(task.running())
                .enabled(!chosen.is_empty());
            add.show(ui, pal).clicked()
        });
        let add = add || submitted(ui, &typed);
        if add {
            typed.request_focus();
        }
        if !name.is_empty() {
            self.forms.names.insert(key, name);
        }
        if add && !chosen.is_empty() && !task.running() {
            self.issue(command);
        }
    }

    /// Whoever looks after the group first, then everybody else, by name.
    fn members(&mut self, ui: &mut Ui, pal: &Palette, names: Names, group: &GroupSnapshot) {
        let mut members: Vec<_> = group.members.iter().collect();
        members.sort_by_cached_key(|member| {
            let rank = match member.role {
                GroupRole::Owner => 0,
                GroupRole::Moderator => 1,
                GroupRole::Member => 2,
            };
            (rank, names.of(&member.code).to_lowercase())
        });
        settings_group(ui, pal, None, |ui| {
            for member in members {
                keyed(ui, ("member", &member.code), |ui| {
                    let name = names.of(&member.code);
                    let mut row = SettingsRow::new(name)
                        .you(member.code == *self.me)
                        .avatar(name, self.presence(member));
                    if name == member.code {
                        row = row.code(name);
                    }
                    let more = row.show(ui, pal, |ui| {
                        if member.role != GroupRole::Member {
                            value(ui, pal, role_name(member.role));
                        }
                        if !self.has_menu(group, member) {
                            // The roles stay in one column.
                            ui.allocate_space(egui::Vec2::splat(32.0));
                            return None;
                        }
                        let label = format!("More for {name}");
                        let more = IconButton::new(Icon::More, &label);
                        // A role before it doesn't make it another button.
                        Some(keyed(ui, "more", |ui| more.show(ui, pal)))
                    });
                    if let Some(more) = more {
                        menu(ui, pal, &more, |ui| {
                            self.member_menu(ui, pal, names, group, member);
                        });
                    }
                });
            }
        });
    }

    fn invitations(&mut self, ui: &mut Ui, pal: &Palette, group: &GroupSnapshot) {
        let Content::Invitations { life, fresh, .. } = &self.private.content else {
            return;
        };
        let life = *life;
        let ends = |at| dates::moment(at).unwrap_or_else(|| "it expires".into());
        let fresh = fresh.as_ref().and_then(|new| {
            let open = group.invites.iter().find(|open| open.id == new.id)?;
            Some((
                new.id.clone(),
                self.new_invitation()?,
                ends(open.expires_at),
            ))
        });
        let mine = |c: &GroupCommand| matches!(c, GroupCommand::CreateInvite { group_id, .. } if *group_id == group.id);
        let task = self.task(mine);
        let (mut picked, mut again) = (None, false);
        let create = settings_group(ui, pal, None, |ui| {
            let create = settings_row(ui, pal, "Works for", "", |ui| {
                picked = segmented(ui, pal, "Works for", &Life::ALL, life);
                let button = match fresh {
                    Some(_) => Button::neutral("Create another"),
                    None => Button::primary("Create and copy"),
                };
                button.busy(task.running()).show(ui, pal)
            });
            again = failure_row(ui, pal, task, |error| match error {
                GroupError::LimitReached => {
                    "A group can have up to 32 open invitations. Revoke one first."
                }
                _ => explanation(error),
            });
            create
        });
        if let Some((id, invitation, ends)) = &fresh {
            let (title, copy, friend) = if self.links {
                let sees = "Whoever opens it sees the name of the group.";
                ("Invitation link", "Copy link", sees.to_owned())
            } else {
                let enters = format!(
                    "This server can't open links yet. On {}, your friend chooses Add a group and \
                     enters this code.",
                    origin(invitation)
                );
                ("Invitation code", "Copy code", enters)
            };
            let invitation = self.passed_on(invitation);
            settings_group(ui, pal, Some(title), |ui| {
                settings_block(ui, pal, |ui| {
                    let copy = keyed(ui, ("link", id), |ui| {
                        copy_field(ui, pal, copy, &invitation, Kind::Primary)
                    });
                    let sentence =
                        format!("Copied. Works once, for one person, until {ends}. {friend}");
                    heard(&wrapped(ui, text(sentence, 12.5, pal.text_muted)));
                    // The next step, so the keyboard goes on there. Enter once
                    // more would make another one.
                    if create.has_focus() && appeared(&copy) {
                        copy.request_focus();
                    }
                });
            });
        }
        if again {
            self.retry();
        }
        if let (Some(picked), Content::Invitations { life, .. }) =
            (picked, &mut self.private.content)
        {
            *life = picked;
        }
        if create.clicked() {
            self.issue(GroupCommand::CreateInvite {
                group_id: group.id.clone(),
                ttl_seconds: life.seconds(),
            });
        }
        let mut open: Vec<_> = group.invites.iter().collect();
        open.sort_by_key(|invite| invite.expires_at);
        settings_group(ui, pal, Some("Open invitations"), |ui| {
            for invite in &open {
                keyed(ui, ("invitation", &invite.id), |ui| {
                    let until = ends(invite.expires_at);
                    let title = format!("Works until {until}");
                    let which = format!("the invitation that works until {until}");
                    let row = SettingsRow::new(&title).icon(Icon::Link);
                    let revoke = row.show(ui, pal, |ui| {
                        if fresh.as_ref().is_some_and(|(id, ..)| *id == invite.id) {
                            tag(ui, pal, "New");
                        }
                        let revoke = Button::neutral("Revoke").about(&which);
                        keyed(ui, "revoke", |ui| revoke.show(ui, pal).clicked())
                    });
                    if revoke {
                        self.ask_first(GroupCommand::RevokeInvite {
                            group_id: group.id.clone(),
                            invite_id: invite.id.clone(),
                        });
                    }
                });
            }
            if open.is_empty() {
                nothing(ui, pal, "No open invitations.");
            }
        });
    }

    fn banned(&mut self, ui: &mut Ui, pal: &Palette, names: Names, group: &GroupSnapshot) {
        let mut bans: Vec<_> = group.bans.iter().collect();
        bans.sort_by_cached_key(|code| names.of(code).to_lowercase());
        settings_group(ui, pal, None, |ui| {
            for code in bans {
                keyed(ui, ("banned", code), |ui| {
                    let name = names.of(code);
                    let command = GroupCommand::Unban {
                        group_id: group.id.clone(),
                        code: code.clone(),
                    };
                    let running = self.task(|c| *c == command).running();
                    let row = SettingsRow::new(name).code(code);
                    let unban = row.avatar(name, Presence::None).show(ui, pal, |ui| {
                        let button = Button::neutral("Unban").about(name).busy(running);
                        button.show(ui, pal).clicked()
                    });
                    if unban {
                        self.issue(command);
                    }
                });
            }
            if group.bans.is_empty() {
                nothing(ui, pal, "Nobody is banned.");
            }
            let unbanning = |c: &GroupCommand| matches!(c, GroupCommand::Unban { group_id, .. } if *group_id == group.id);
            if failure_row(ui, pal, self.task(unbanning), explanation) {
                self.retry();
            }
        });
    }

    fn danger(
        &mut self,
        ui: &mut Ui,
        pal: &Palette,
        names: Names,
        group: &GroupSnapshot,
        role: GroupRole,
    ) {
        let group_id = group.id.clone();
        let mut ask = None;
        settings_group(ui, pal, None, |ui| {
            if role != GroupRole::Owner {
                let sub = "You lose its channels, and need a new invitation to come back.";
                let leave = settings_row(ui, pal, "Leave this group", sub, |ui| {
                    Button::danger("Leave group").show(ui, pal).clicked()
                });
                if leave {
                    ask = Some(GroupCommand::Leave { group_id });
                }
                return;
            }
            let mut others: Vec<_> = group
                .members
                .iter()
                .filter(|member| member.code != *self.me)
                .map(|member| (member.code.as_str(), names.of(&member.code)))
                .collect();
            others.sort_by_cached_key(|(_, name)| name.to_lowercase());
            let sub = if others.is_empty() {
                "Owners can't leave. Invite somebody who can take it over."
            } else {
                "Owners can't leave. Give the group to somebody else first."
            };
            let next = settings_row(ui, pal, "Give the group away", sub, |ui| {
                ui.add_enabled_ui(!others.is_empty(), |ui| {
                    Select::new("Give the group to")
                        .width(180.0)
                        .empty("Choose a member")
                        .show(ui, pal, &others, "")
                })
                .inner
            });
            if let Some(code) = next {
                ask = Some(GroupCommand::Transfer {
                    group_id: group_id.clone(),
                    code: code.to_owned(),
                });
            }
            let sub = "Its channels, messages and files are gone for everybody.";
            let delete = settings_row(ui, pal, "Delete this group", sub, |ui| {
                Button::danger("Delete group").show(ui, pal).clicked()
            });
            if delete {
                ask = Some(GroupCommand::Delete { group_id });
            }
        });
        if let Some(command) = ask {
            self.ask_first(command);
        }
    }
}

/// The last row of a card in which something didn't work: why, and another
/// try when the server never decided. True when the user asks for one, see
/// [`Groups::retry`]. It goes with the next command and with the page.
pub(super) fn failure_row(
    ui: &mut Ui,
    pal: &Palette,
    task: Task,
    explain: impl Fn(GroupError) -> &'static str,
) -> bool {
    let Task::Failed(error) = task else {
        return false;
    };
    let undecided = worth_retrying(error);
    let mut why = explain(error);
    if undecided {
        // The button says the rest.
        why = why.trim_end_matches(" Try again.");
    }
    let row = SettingsRow::error(why).icon(Icon::Warning);
    row.show(ui, pal, |ui| {
        undecided && Button::neutral("Try again").show(ui, pal).clicked()
    })
}

/// What a row says at its end when there is nothing to change.
fn value(ui: &mut Ui, pal: &Palette, words: &str) {
    ui.add(plain(text(words, 13.5, pal.text_muted)));
}

/// The one row of a list without entries.
pub(super) fn nothing(ui: &mut Ui, pal: &Palette, sentence: &str) {
    settings_block(ui, pal, |ui| value(ui, pal, sentence));
}

/// One sentence under the title of a section. An older server knows no links, only
/// their codes.
fn sub(section: Section, links: bool) -> &'static str {
    match section {
        Section::Overview | Section::Danger => "",
        Section::Channels => "Everyone in the group can open every channel.",
        Section::Members => "Moderators invite, remove and ban people, and change channels.",
        Section::Invitations if links => "Send each friend a link of their own.",
        Section::Invitations => "Send each friend a code of their own.",
        Section::Banned => {
            "Banned people can't come back, even with an invitation, until you unban them."
        }
    }
}
