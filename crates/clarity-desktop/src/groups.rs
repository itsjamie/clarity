//! Private group management. Each request owns its own reply channel.
use crate::{theme::Palette, ui::heading};
use clarity_client::presence::{
    PresenceConfig, group_command_as, group_creator_key, group_public_key,
};
use clarity_identity::Store;
use clarity_protocol::{
    ChannelKind, GroupCommand, GroupError, GroupReply, GroupRole, GroupSnapshot,
};
use tokio::sync::oneshot;

type Reply = Result<GroupReply, GroupError>;

/// Initial opens with List. Start moves any idle view to Waiting, which
/// accepts only its own receiver's completion into Loaded or Failed.
/// There is no terminal state. Server or key changes drop the whole view,
/// including the receiver, so an old response cannot enter the new view.
#[derive(Default)]
enum View {
    #[default]
    Initial,
    Waiting(oneshot::Receiver<Reply>),
    Loaded(GroupReply),
    Failed(GroupError),
}

impl View {
    fn start(&mut self, rx: oneshot::Receiver<Reply>) -> bool {
        if matches!(self, Self::Waiting(_)) {
            return false;
        }
        *self = Self::Waiting(rx);
        true
    }

    fn finish(&mut self, result: Reply) {
        if matches!(self, Self::Waiting(_)) {
            *self = match result {
                Ok(reply) => Self::Loaded(reply),
                Err(error) => Self::Failed(error),
            };
        }
    }
}

#[derive(Default)]
pub struct Groups {
    view: View,
    primary: Option<[u8; 32]>,
    device_key: String,
    name: String,
    token: String,
    channels: std::collections::HashMap<String, String>,
}

impl Groups {
    /// Preserve only the account selection within this server and signer binding.
    pub fn hide(&mut self) {
        *self = Self {
            primary: self.primary,
            ..Self::default()
        };
    }

    fn select(&mut self, primary: Option<[u8; 32]>) {
        self.primary = primary;
        self.hide();
    }

    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        pal: &Palette,
        store: &Store,
        runtime: Option<&tokio::runtime::Handle>,
    ) {
        if let View::Waiting(rx) = &mut self.view {
            match rx.try_recv() {
                Ok(reply) => self.view.finish(reply),
                Err(oneshot::error::TryRecvError::Empty) => {}
                Err(oneshot::error::TryRecvError::Closed) => {
                    self.view.finish(Err(GroupError::Unavailable))
                }
            }
        }
        let Some(identity) = store.identity.as_ref() else {
            return;
        };
        let code = self.primary.map_or_else(
            || identity.friend_code(),
            |key| clarity_protocol::code::encode(&key),
        );
        let mut action = matches!(self.view, View::Initial).then_some(GroupCommand::List);
        crate::screens::scrolled_page(ui, pal, |ui| {
            ui.label(heading("Private groups", 30.0, pal.text_bright));
            ui.label(format!("Group identity: {code}"));
            ui.add_space(10.0);
            ui.label("Manage membership and channels. Refresh to see changes made by others.");
            ui.add_space(12.0);
            if matches!(self.view, View::Waiting(_)) {
                ui.spinner();
                return;
            }
            if self.primary.is_some() {
                if ui.button("Return to this device’s groups").clicked() {
                    self.select(None);
                    action = Some(GroupCommand::List);
                    return;
                }
            } else {
                let mut selected = None;
                ui.collapsing("Linked devices", |ui| {
                    ui.label("Exchange public keys directly between your own devices. Check the full key before granting access to all your memberships and roles.");
                    ui.monospace(group_creator_key(identity.public_key()));
                    ui.add(egui::TextEdit::singleline(&mut self.device_key).char_limit(48).hint_text("Other device’s public key"));
                    let key = group_public_key(&self.device_key).filter(|k| *k != identity.public_key());
                    if let Some(key) = key {
                        ui.monospace(group_creator_key(key));
                        if ui.button("Use this primary’s memberships").clicked() {
                            selected = Some(key);
                        }
                        ui.push_id(key, |ui| {
                            if confirmed(ui, "Grant this device access", "Confirm full membership access") {
                                action = Some(GroupCommand::LinkDevice {public_key: group_creator_key(key)});
                                self.device_key.clear();
                            }
                        });
                    } else if !self.device_key.is_empty() {
                        ui.label("Enter a different device’s full public key.");
                    }
                    if ui.button("Review linked devices").clicked() {
                        action = Some(GroupCommand::ListDevices);
                    }
                });
                if let Some(key) = selected {
                    self.select(Some(key));
                    action = Some(GroupCommand::List);
                    return;
                }
            }
            ui.horizontal_wrapped(|ui| {
                if ui.button("Refresh").clicked() {
                    action = Some(GroupCommand::List);
                }
                ui.add(
                    egui::TextEdit::singleline(&mut self.token)
                        .password(true)
                        .hint_text("Single-use invitation"),
                );
                if ui
                    .add_enabled(!self.token.trim().is_empty(), egui::Button::new("Join"))
                    .clicked()
                {
                    action = Some(GroupCommand::Redeem {
                        token: self.token.trim().to_owned(),
                    });
                    self.token.clear();
                }
            });
            ui.horizontal_wrapped(|ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut self.name)
                        .char_limit(48)
                        .hint_text("New group name"),
                );
                if ui
                    .add_enabled(
                        self.primary.is_none() && !self.name.trim().is_empty(),
                        egui::Button::new("Create group"),
                    )
                    .on_hover_text("Requires the server's configured creator key")
                    .clicked()
                {
                    action = Some(GroupCommand::Create {
                        name: self.name.trim().to_owned(),
                    });
                }
                if ui
                    .button("Copy public key")
                    .on_hover_text("For GROUPS_CREATOR_KEY on your server")
                    .clicked()
                {
                    ui.ctx()
                        .copy_text(clarity_client::presence::group_creator_key(
                            identity.public_key(),
                        ));
                }
            });
            ui.add_space(14.0);
            let groups = match &self.view {
                View::Initial | View::Waiting(_) => return,
                View::Failed(error) => {
                    ui.colored_label(pal.amber, explanation(*error));
                    return;
                }
                View::Loaded(GroupReply::Snapshot { groups }) => groups,
                View::Loaded(GroupReply::Devices { public_keys }) => {
                    ui.label(format!(
                        "{} linked devices. Refresh to return to groups.",
                        public_keys.len()
                    ));
                    for key in public_keys {
                        ui.push_id(key, |ui| {
                            ui.monospace(key);
                            if confirmed(ui, "Revoke device", "Confirm revocation") {
                                action = Some(GroupCommand::RevokeDevice {
                                    public_key: key.clone(),
                                });
                            }
                        });
                    }
                    return;
                }
                View::Loaded(GroupReply::InviteCreated {
                    groups,
                    token,
                    invite_id,
                }) => {
                    ui.horizontal_wrapped(|ui| {
                        ui.monospace(invite_id.chars().take(8).collect::<String>());
                        if ui.button("Copy invite").clicked() {
                            ui.ctx().copy_text(token.clone());
                        }
                        ui.label("Valid for one hour. Copy before refreshing and share privately.");
                    });
                    groups
                }
            };
            if groups.is_empty() {
                ui.label("Ask a friend for an invite to get started.");
            }
            self.channels
                .retain(|id, _| groups.iter().any(|g| &g.id == id));
            for group in groups {
                ui.push_id(&group.id, |ui| {
                    ui.separator();
                    ui.label(heading(&group.name, 20.0, pal.text_bright));
                    let role = group
                        .members
                        .iter()
                        .find(|m| m.code == code)
                        .map(|m| m.role);
                    for channel in &group.channels {
                        ui.label(format!("{:?}   {}", channel.kind, channel.name));
                    }
                    members(ui, store, group, role, &code, &mut action);
                    if matches!(role, Some(GroupRole::Owner | GroupRole::Moderator)) {
                        manage(
                            ui,
                            group,
                            role == Some(GroupRole::Owner),
                            self.channels.entry(group.id.clone()).or_default(),
                            &mut action,
                        );
                    }
                    ui.add_space(10.0);
                });
            }
        });
        let Some(command) = action else { return };
        ui.ctx().request_repaint();
        let (mut tx, rx) = oneshot::channel();
        if !self.view.start(rx) {
            return;
        }
        let (Some(rt), Some((url, origin))) = (
            runtime,
            crate::presence::presence_endpoint(&store.settings.signaling_server),
        ) else {
            self.view.finish(Err(GroupError::Unavailable));
            return;
        };
        let signer = identity.clone();
        let config = PresenceConfig {
            url: url.trim_end_matches("/presence").to_owned() + "/groups",
            origin,
            public_key: identity.public_key().to_vec(),
            sign: std::sync::Arc::new(move |data| signer.sign(data)),
        };
        let ctx = ui.ctx().clone();
        let primary = self.primary;
        rt.spawn(async move {
            tokio::select! {
                biased;
                _ = tx.closed() => {},
                result = group_command_as(config, primary, command) => {
                    let _ = tx.send(result);
                    ctx.request_repaint();
                }
            }
        });
    }
}

fn confirmed(ui: &mut egui::Ui, label: &str, confirm: &str) -> bool {
    ui.menu_button(label, |ui| {
        let response = ui.button(confirm);
        if response.clicked() {
            ui.close();
        }
        response.clicked()
    })
    .inner
    .unwrap_or(false)
}

fn members(
    ui: &mut egui::Ui,
    store: &Store,
    group: &GroupSnapshot,
    role: Option<GroupRole>,
    actor: &str,
    action: &mut Option<GroupCommand>,
) {
    let owner = role == Some(GroupRole::Owner);
    let group_id = &group.id;
    ui.collapsing(format!("{} members", group.members.len()), |ui| {
        for member in &group.members {
            let code = &member.code;
            ui.push_id(code, |ui| {
                ui.horizontal_wrapped(|ui| {
                    if let Some(name) = store.contacts.name_of(code) {
                        ui.label(name);
                    }
                    ui.label(format!("{}   {:?}", code, member.role));
                    if code == actor {
                        return;
                    }
                    if owner {
                        let (label, role) = if member.role == GroupRole::Moderator {
                            ("Remove moderator", GroupRole::Member)
                        } else {
                            ("Make moderator", GroupRole::Moderator)
                        };
                        if confirmed(ui, label, &format!("{label} for {code}?")) {
                            *action = Some(GroupCommand::SetRole {
                                group_id: group_id.clone(),
                                code: code.clone(),
                                role,
                            });
                        }
                        if confirmed(
                            ui,
                            "Transfer ownership",
                            &format!("Give {code} ownership and lose owner access"),
                        ) {
                            *action = Some(GroupCommand::Transfer {
                                group_id: group_id.clone(),
                                code: code.clone(),
                            });
                        }
                    }
                    if owner
                        || (role == Some(GroupRole::Moderator) && member.role == GroupRole::Member)
                    {
                        if confirmed(ui, "Kick", &format!("Remove {code}")) {
                            *action = Some(GroupCommand::Kick {
                                group_id: group_id.clone(),
                                code: code.clone(),
                            });
                        }
                        if confirmed(ui, "Ban", &format!("Ban {code} from rejoining")) {
                            *action = Some(GroupCommand::Ban {
                                group_id: group_id.clone(),
                                code: code.clone(),
                            });
                        }
                    }
                });
            });
        }
        for code in &group.bans {
            if confirmed(
                ui,
                &format!("Unban {code}"),
                "Allow rejoining by invitation",
            ) {
                *action = Some(GroupCommand::Unban {
                    group_id: group_id.clone(),
                    code: code.clone(),
                });
            }
        }
        if !owner && confirmed(ui, "Leave group", "Leave and require a new invitation") {
            *action = Some(GroupCommand::Leave {
                group_id: group_id.clone(),
            });
        }
    });
}

fn manage(
    ui: &mut egui::Ui,
    group: &GroupSnapshot,
    owner: bool,
    channel: &mut String,
    action: &mut Option<GroupCommand>,
) {
    ui.collapsing("Manage channels and invites", |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.add(
                egui::TextEdit::singleline(channel)
                    .hint_text("New name")
                    .char_limit(48),
            );
            for (label, kind) in [
                ("Add text", ChannelKind::Text),
                ("Add voice", ChannelKind::Voice),
            ] {
                if ui
                    .add_enabled(!channel.trim().is_empty(), egui::Button::new(label))
                    .clicked()
                {
                    *action = Some(GroupCommand::CreateChannel {
                        group_id: group.id.clone(),
                        name: channel.trim().to_owned(),
                        kind,
                    });
                    channel.clear();
                }
            }
        });
        let name = channel.trim();
        if owner {
            ui.horizontal_wrapped(|ui| {
                if ui
                    .add_enabled(!name.is_empty(), egui::Button::new("Rename group"))
                    .clicked()
                {
                    *action = Some(GroupCommand::Rename {
                        group_id: group.id.clone(),
                        name: name.into(),
                    });
                }
                if confirmed(
                    ui,
                    "Delete group",
                    &format!("Permanently delete {}", group.name),
                ) {
                    *action = Some(GroupCommand::Delete {
                        group_id: group.id.clone(),
                    });
                }
            });
        }
        for item in &group.channels {
            ui.push_id(&item.id, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.label(format!("{:?}   {}", item.kind, item.name));
                    if ui
                        .add_enabled(!name.is_empty(), egui::Button::new("Rename"))
                        .clicked()
                    {
                        *action = Some(GroupCommand::RenameChannel {
                            group_id: group.id.clone(),
                            channel_id: item.id.clone(),
                            name: name.into(),
                        });
                    }
                    if confirmed(ui, "Delete channel", &format!("Delete {}", item.name)) {
                        *action = Some(GroupCommand::DeleteChannel {
                            group_id: group.id.clone(),
                            channel_id: item.id.clone(),
                        });
                    }
                });
            });
        }
        if ui.button("Create one-hour invite").clicked() {
            *action = Some(GroupCommand::CreateInvite {
                group_id: group.id.clone(),
                ttl_seconds: 3600,
            });
        }
        for invite in &group.invites {
            ui.horizontal_wrapped(|ui| {
                ui.monospace(invite.id.chars().take(8).collect::<String>());
                if ui.button("Revoke").clicked() {
                    *action = Some(GroupCommand::RevokeInvite {
                        group_id: group.id.clone(),
                        invite_id: invite.id.clone(),
                    });
                }
            });
        }
    });
}

fn explanation(error: GroupError) -> &'static str {
    match error {
        GroupError::Invalid => "Check the name or invitation and try again.",
        GroupError::Forbidden => {
            "Permission denied. Check your role, device grant and server creator key."
        }
        GroupError::NotFound => "No longer available. Refresh to see your current memberships.",
        GroupError::Conflict => {
            "That change conflicts with the current group. Refresh and check again."
        }
        GroupError::LimitReached => "Group limit reached. Ask the owner to free space.",
        GroupError::InvalidInvite => "Invitation unavailable. Ask for a fresh invitation.",
        GroupError::Unavailable => {
            "Check the server address and whether groups are enabled. Refresh before retrying a change."
        }
        GroupError::RateLimited => "Too many requests. Wait a minute and refresh.",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn switching_account_retires_requests_and_navigation_preserves_only_the_selection() {
        let mut groups = Groups::default();
        let (tx, rx) = oneshot::channel();
        groups.view.start(rx);
        groups.select(Some([1; 32]));
        assert!(tx.is_closed());
        groups.token = "sensitive".into();
        groups.hide();
        assert_eq!(groups.primary, Some([1; 32]));
        assert!(groups.token.is_empty());
        groups.select(None);
        assert!(groups.primary.is_none());
        assert!(matches!(groups.view, View::Initial));
    }

    #[test]
    fn only_one_request_at_a_time_and_retiring_the_view_discards_its_reply() {
        let mut view = View::default();
        let (sender, rx) = oneshot::channel();
        assert!(view.start(rx));
        assert!(!view.start(oneshot::channel().1));
        drop(view);
        assert!(sender.send(Err(GroupError::Unavailable)).is_err());
    }

    #[test]
    fn failed_requests_can_refresh_and_loaded_views_accept_new_commands() {
        let mut view = View::default();
        view.finish(Err(GroupError::Unavailable));
        assert!(matches!(view, View::Initial));
        assert!(view.start(oneshot::channel().1));
        view.finish(Err(GroupError::Forbidden));
        assert!(matches!(view, View::Failed(GroupError::Forbidden)));
        assert!(view.start(oneshot::channel().1));
        view.finish(Ok(GroupReply::Snapshot { groups: vec![] }));
        assert!(matches!(view, View::Loaded(_)));
        assert!(view.start(oneshot::channel().1));
    }
}
