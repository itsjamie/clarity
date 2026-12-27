//! Pages without a conversation: joining or creating a group, a group with
//! no text channel, and a direct message that waits for an answer.
use super::{
    Connection, Groups, Intent, Section, account::Account, direct, explanation, members::SHOW_ME,
    place::role, private::Content,
};
use crate::{
    icons::Icon,
    names::Names,
    page::{page_column, page_header},
    pasted::Pasted,
    theme::Palette,
    ui::{
        Button, Field, IconButton, Presence, Size, Tone, avatar_with, card, card_pair,
        centered_column, centered_text, close_layer, copy_text, empty_state, keyed, menu,
        menu_danger, menu_item, menu_separator, note, plain, settings_group, settings_row,
        starts_here, strong, submitted, switch_row, text, wrapped,
    },
};
use clarity_identity::Store;
use clarity_protocol::{
    DirectConversation, DirectState, GroupChannel, GroupCommand, GroupSnapshot,
};
use egui::Ui;

const NAME_LIMIT: usize = 48;

/// What a card of the Add page is for.
fn card_title(ui: &mut Ui, pal: &Palette, title: &str, sub: &str) {
    ui.spacing_mut().item_spacing.y = 4.0;
    ui.add(plain(strong(title, 15.0, pal.text_bright)));
    wrapped(ui, text(sub, 12.5, pal.text_muted));
    ui.add_space(12.0);
}

impl Groups {
    /// Joining and creating a group, and what stands in the way of it.
    pub(super) fn add_page(&mut self, ui: &mut Ui, pal: &Palette, store: &Store) {
        let sub = "A group is where you and your friends chat, call and share screens.";
        page_column(ui, pal, "Add a group", sub, |ui| {
            self.banners(ui, pal, egui::Margin::ZERO);
            // Only a list that arrived says who can create groups.
            let known = self.loaded();
            if self.connection() == Connection::NotEnabled {
                if !known {
                    let title = "Groups aren't turned on for this server";
                    let sub = "Whoever runs the server turns them on. Then they appear here by \
                               themselves.";
                    settings_group(ui, pal, None, |ui| {
                        settings_row(ui, pal, title, sub, |_| {});
                    });
                }
                return;
            }
            if known && self.may_create {
                return card_pair(ui, pal, |ui, at| match at {
                    0 => self.join_card(ui, pal, store),
                    _ => self.create_card(ui, pal),
                });
            }
            let margin = egui::Margin::same(16);
            card(ui, pal.card, pal.border_soft, margin, |ui| {
                ui.set_width(ui.available_width());
                self.join_card(ui, pal, store);
            });
            if known {
                let sub = match self.account {
                    Account::Own => {
                        "Whoever runs this server creates groups, and a link from a friend gets \
                         you into one."
                    }
                    _ => "Only the first device of an account can create one.",
                };
                settings_group(ui, pal, None, |ui| {
                    settings_row(ui, pal, "Want a new group?", sub, |_| {});
                });
            }
        });
    }

    /// Takes what a friend sent. An invitation shows its group first, and
    /// nothing is sent before that.
    fn join_card(&mut self, ui: &mut Ui, pal: &Palette, store: &Store) {
        let (mut link, mut wrong) = match &mut self.private.content {
            Content::Add { link, wrong } => (std::mem::take(link), *wrong),
            // The page opens in the next frame.
            _ => Default::default(),
        };
        let server = &store.settings.signaling_server;
        let found = Pasted::answer(&link, server).filter(|found| *found != Pasted::Broken);
        let about = match &found {
            Some(found) => found.about(server),
            None => "You see the group before you join it.".into(),
        };
        let why = "That isn't a whole invitation. Copy all of it, and paste it here.";
        // The field is the same one in both layouts of the page, so typing goes
        // on when the list of groups arrives and brings the second card.
        let same = egui::UiBuilder::new().id(egui::Id::new("join a group"));
        let (field, clicked) = ui
            .scope_builder(same, |ui| {
                card_title(
                    ui,
                    pal,
                    "Join a group",
                    "Its owner or a moderator can invite you.",
                );
                let ready = !link.trim().is_empty();
                let button = Button::primary("Continue").size(Size::Large).enabled(ready);
                Field::new("Invitation link or code", &mut link)
                    .hint("Paste it here")
                    .help(&about)
                    .error(wrong.then_some(why))
                    .mono()
                    .show_beside(ui, pal, |ui| button.show(ui, pal).clicked())
            })
            .inner;
        if self.forms.opened(&super::Field::Invitation) {
            field.request_focus();
        }
        wrong &= !field.changed();
        if (submitted(ui, &field) || clicked) && !link.trim().is_empty() {
            match found {
                Some(Pasted::Group(code)) => return self.open_invitation(code),
                Some(other) => {
                    link.clear();
                    self.intents.push(Intent::Follow(other));
                }
                None => wrong = true,
            }
        }
        if let Content::Add {
            link: kept,
            wrong: was,
        } = &mut self.private.content
        {
            (*kept, *was) = (link, wrong);
        }
    }

    fn create_card(&mut self, ui: &mut Ui, pal: &Palette) {
        let task = self.task(|c| matches!(c, GroupCommand::Create { .. }));
        let mut name = std::mem::take(&mut self.forms.group);
        let error = self
            .failure(|c| matches!(c, GroupCommand::Create { name: tried } if tried == name.trim()));
        let ready = !name.trim().is_empty();
        card_title(
            ui,
            pal,
            "Create a group",
            "You own it and decide who joins.",
        );
        let button = Button::neutral("Create").size(Size::Large);
        let button = button.busy(task.running()).enabled(ready);
        let (field, clicked) = Field::new("Group name", &mut name)
            .hint("Weekend crew")
            .help("You can change it later.")
            .error(error)
            .limit(NAME_LIMIT)
            .show_beside(ui, pal, |ui| button.show(ui, pal).clicked());
        if (submitted(ui, &field) || clicked) && ready && !task.running() {
            let name = name.trim().to_owned();
            self.issue(GroupCommand::Create { name });
        }
        self.forms.group = name;
        ui.add_space(8.0);
        // Asked here, because nobody would look for it later, and a group where
        // everybody seems to be away is of no use.
        let sub = "Members of the group see it. You can change it in the group's menu.";
        if switch_row(ui, pal, !self.forms.hidden, SHOW_ME, sub) {
            self.forms.hidden = !self.forms.hidden;
        }
    }

    /// Why the last command that `same` recognizes failed. Using its button
    /// again is the way to try again.
    fn failure(&self, same: impl Fn(&GroupCommand) -> bool) -> Option<&'static str> {
        self.task(same).error().map(explanation)
    }

    /// Restoring a selection never starts audio or switches an existing call.
    pub(super) fn voice_page(
        &mut self,
        ui: &mut Ui,
        pal: &Palette,
        group: &GroupSnapshot,
        channel: &GroupChannel,
    ) {
        let available = self.can_join_call(&group.id, &channel.id);
        let body = if available {
            "You'll join with your microphone muted."
        } else {
            "Calls aren't available on this server."
        };
        let join = empty_state(ui, pal, Icon::Speaker, &channel.name, body, |ui| {
            available && Button::primary("Join call").show(ui, pal).clicked()
        });
        if join {
            self.intents.push(Intent::JoinCall {
                group: group.id.clone(),
                channel: channel.id.clone(),
            });
        }
    }

    /// A group whose channels are gone, or that never had one. The
    /// sidebar says which group it is.
    pub(super) fn empty_page(&mut self, ui: &mut Ui, pal: &Palette, group: &GroupSnapshot) {
        let manages = Section::Channels.open_to(role(group, &self.me));
        let body = if manages {
            "Add one to start talking."
        } else {
            "An owner or a moderator can add one."
        };
        let title = "No text channels yet";
        let add = empty_state(ui, pal, Icon::Hash, title, body, |ui| {
            manages && Button::primary("Add a channel").show(ui, pal).clicked()
        });
        if add {
            self.add_channel(&group.id, false);
        }
    }

    /// A direct message: the request in the middle, or the conversation.
    pub(super) fn direct_page(
        &mut self,
        ui: &mut Ui,
        pal: &Palette,
        names: Names,
        group: &GroupSnapshot,
    ) {
        let Some(direct) = &group.direct else { return };
        let history = direct::channel(group).or_else(|| direct::archive(group));
        if let Some(channel) = history {
            return self.conversation_page(ui, pal, names, group, channel, false);
        }
        let name = names.of(&direct.peer);
        page_header(
            ui,
            pal,
            |ui| {
                avatar_with(ui, pal, 24.0, name, Presence::None);
                ui.add(plain(strong(name, 15.0, pal.text_bright)));
            },
            |ui| self.direct_menu(ui, pal, names, group, direct),
        );
        const WIDTH: f32 = 400.0;
        centered_column(ui, WIDTH, |ui| {
            let margin = egui::Margin::same(24);
            card(ui, pal.card, pal.border_soft, margin, |ui| {
                ui.set_width(ui.available_width());
                keyed(ui, ("request", &group.id), |ui| {
                    self.request(ui, pal, names, group, direct);
                });
            });
        });
    }

    fn request(
        &mut self,
        ui: &mut Ui,
        pal: &Palette,
        names: Names,
        group: &GroupSnapshot,
        direct: &DirectConversation,
    ) {
        let code = &direct.peer;
        let name = names.of(code);
        let incoming = direct.state == DirectState::Incoming;
        ui.spacing_mut().item_spacing.y = 0.0;
        ui.vertical_centered(|ui| {
            avatar_with(ui, pal, 64.0, name, Presence::None);
            ui.add_space(16.0);
            let title = if incoming {
                format!("{name} wants to message you")
            } else {
                format!("Waiting for {name} to accept")
            };
            let font = egui::FontId::new(17.0, crate::theme::medium());
            starts_here(&centered_text(ui, &title, font, pal.text_bright));
            ui.add_space(4.0);
            let line = |ui: &mut Ui, sentence: &str| {
                let font = egui::FontId::proportional(13.5);
                centered_text(ui, sentence, font, pal.text_muted);
            };
            if let Some(shared) = self.shared_with(code) {
                line(ui, &format!("You are both in {shared}."));
            }
            if !incoming {
                line(ui, "You can write as soon as they do.");
            }
            ui.add_space(8.0);
            // Anybody can choose any name, so the code decides who this is.
            copy_text(ui, pal, "Copy friend code", code);
        });
        ui.add_space(20.0);
        let id = group.id.clone();
        let accept = GroupCommand::AcceptDirect { id: id.clone() };
        let dismiss = GroupCommand::DismissDirect { id };
        let accepting = self.task(|c| *c == accept).running();
        let dismissing = self.task(|c| *c == dismiss).running();
        let label = if incoming {
            "Decline"
        } else {
            "Cancel request"
        };
        let no = Button::neutral(label).busy(dismissing).enabled(!accepting);
        let no = no.size(Size::Large).full_width();
        let yes = Button::primary("Accept")
            .busy(accepting)
            .enabled(!dismissing);
        let yes = yes.size(Size::Large).full_width();
        let chosen = if incoming {
            ui.columns(2, |columns| {
                let no = no.show(&mut columns[0], pal).clicked();
                let yes = yes.show(&mut columns[1], pal).clicked();
                match (no, yes) {
                    (true, _) => Some(dismiss.clone()),
                    (_, true) => Some(accept.clone()),
                    _ => None,
                }
            })
        } else {
            let clicked = no.show(ui, pal).clicked();
            clicked.then(|| dismiss.clone())
        };
        if let Some(command) = chosen {
            self.issue(command);
        }
        if let Some(why) = self.failure(|c| *c == accept || *c == dismiss) {
            ui.add_space(12.0);
            ui.vertical_centered(|ui| note(ui, pal, Tone::Error, why));
        }
        if incoming {
            ui.add_space(12.0);
            let sentence = "Messages are saved on your server. Whoever runs it can read them.";
            let font = egui::FontId::proportional(12.5);
            centered_text(ui, sentence, font, pal.text_dim);
        }
    }

    /// What can be done about a direct message, behind the button in its header.
    pub(super) fn direct_menu(
        &mut self,
        ui: &mut Ui,
        pal: &Palette,
        names: Names,
        group: &GroupSnapshot,
        direct: &DirectConversation,
    ) {
        let more = IconButton::new(Icon::More, "More").show(ui, pal);
        let mut ask = None;
        menu(ui, pal, &more, |ui| {
            let code = &direct.peer;
            if menu_item(ui, pal, Some(Icon::Copy), "Copy friend code").clicked() {
                ui.ctx().copy_text(code.clone());
            }
            if !names.is_contact(code)
                && menu_item(ui, pal, Some(Icon::PersonAdd), "Add friend").clicked()
            {
                self.intents.push(Intent::AddFriend(code.clone()));
            }
            menu_separator(ui, pal);
            let id = group.id.clone();
            match direct.state {
                DirectState::Active => {
                    if menu_danger(ui, pal, Some(Icon::Archive), "End conversation").clicked() {
                        ask = Some(GroupCommand::EndDirect { id });
                    }
                }
                DirectState::Archived => {
                    if menu_danger(ui, pal, Some(Icon::Trash), "Erase messages").clicked() {
                        ask = Some(GroupCommand::EraseArchive { id });
                    }
                    // Whoever ended it can already not write here.
                    return;
                }
                DirectState::Incoming | DirectState::Outgoing => {}
            }
            let label = format!("Block {}", names.of(code));
            if menu_danger(ui, pal, Some(Icon::EyeOff), &label).clicked() {
                ask = Some(GroupCommand::Block { code: code.clone() });
            }
        });
        if let Some(command) = ask {
            self.ask_first(command);
            close_layer(ui);
        }
    }
}
