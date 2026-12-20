//! Private group management. Each request owns its own reply channel.
use crate::{theme::Palette, ui::heading};
use clarity_client::presence::{PresenceConfig, group_command};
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
    name: String,
    token: String,
    channels: std::collections::HashMap<String, String>,
}

impl Groups {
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
        let code = identity.friend_code();
        let mut action = matches!(self.view, View::Initial).then_some(GroupCommand::List);
        crate::screens::scrolled_page(ui, pal, |ui| {
            ui.label(heading("Private groups", 30.0, pal.text_bright));
            ui.add_space(10.0);
            ui.label("Manage membership and channels. Refresh to see changes made by others.");
            ui.add_space(12.0);
            if matches!(self.view, View::Waiting(_)) {
                ui.spinner();
                return;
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
                        !self.name.trim().is_empty(),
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
                    ui.collapsing(format!("{} members", group.members.len()), |ui| {
                        for member in &group.members {
                            let name = store.contacts.name_of(&member.code).unwrap_or(&member.code);
                            ui.label(format!("{}   {:?}", name, member.role));
                        }
                    });
                    if matches!(role, Some(GroupRole::Owner | GroupRole::Moderator)) {
                        manage(
                            ui,
                            group,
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
        rt.spawn(async move {
            tokio::select! {
                biased;
                _ = tx.closed() => {},
                result = group_command(config, command) => {
                    let _ = tx.send(result);
                    ctx.request_repaint();
                }
            }
        });
    }
}

fn manage(
    ui: &mut egui::Ui,
    group: &GroupSnapshot,
    channel: &mut String,
    action: &mut Option<GroupCommand>,
) {
    ui.collapsing("Manage channels and invites", |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.add(
                egui::TextEdit::singleline(channel)
                    .hint_text("Channel name")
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
            "Permission denied. Only the configured creator can create groups."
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
