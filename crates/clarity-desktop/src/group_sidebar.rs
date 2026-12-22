//! The foreground Groups view owns the only roster and conversation.
//! Sidebar clicks are consumed in the same frame by matching visible rows.
use super::{
    Groups, RefreshMode, View,
    channel_chat::{Chat, channel_label, conversation_label},
    direct,
    group_voice::Destination,
    listed_in, visible_online,
};
use crate::{theme::Palette, ui::section_label};
use clarity_identity::Contacts;
use clarity_protocol::{ChannelKind, DirectState, GroupSnapshot};

pub enum Jump {
    Group(String),
    Channel(String, String),
}

impl Jump {
    pub(super) fn focus(&self, groups: &[GroupSnapshot], chat: &mut Chat) {
        let Self::Channel(id, target) = self else {
            return;
        };
        let Some(group) = groups.iter().find(|g| g.id == *id) else {
            return;
        };
        let allowed = if group.direct.is_some() {
            direct::channel(group).is_some_and(|c| c.id == *target)
        } else {
            group
                .channels
                .iter()
                .any(|c| c.id == *target && c.kind == ChannelKind::Text)
        };
        if allowed {
            chat.focus(id, target);
        }
    }

    pub(super) fn group(&self, id: &str) -> bool {
        matches!(self, Self::Group(group) if group == id)
    }

    pub(super) fn channel(&self, id: &str, target: &str) -> bool {
        matches!(self, Self::Channel(group, channel) if group == id && channel == target)
    }
}

impl Groups {
    pub fn sidebar(
        &mut self,
        ui: &mut egui::Ui,
        pal: &Palette,
        contacts: &Contacts,
    ) -> Option<Jump> {
        let groups = match &self.view {
            View::Roster { groups, .. } | View::Refreshing { groups, .. } => groups,
            _ => return None,
        };
        let mut jump = None;
        ui.scope(|ui| {
            // A timed read starts by itself, so it must not swallow a click.
            if matches!(&self.view, View::Refreshing { mode, .. } if !matches!(mode, RefreshMode::Timed(_)))
            {
                ui.disable();
            }
            ui.spacing_mut().item_spacing.y = 3.0;
            if groups.iter().any(|g| g.direct.is_some()) {
                section_label(ui, pal, "Direct messages", None);
            }
            for group in groups {
                let Some(dm) = &group.direct else { continue };
                let name = contacts.name_of(&dm.peer).unwrap_or(&dm.peer);
                let channel = direct::channel(group);
                let label = match dm.state {
                    DirectState::Incoming => format!("{name} · Request"),
                    DirectState::Outgoing => format!("{name} · Pending"),
                    DirectState::Archived if direct::archive(group).is_some() => {
                        format!("{name} · Archive")
                    }
                    DirectState::Active if let Some(c) = channel => {
                        conversation_label(name, c.unread, c.mentions)
                    }
                    _ => continue,
                };
                let active = channel.is_some_and(|c| self.chat.selected(&c.id));
                if ui
                    .push_id(&group.id, |ui| ui.selectable_label(active, label))
                    .inner
                    .clicked()
                {
                    jump = Some(match channel {
                        Some(c) => Jump::Channel(group.id.clone(), c.id.clone()),
                        None => Jump::Group(group.id.clone()),
                    });
                }
            }
            if groups.iter().any(|g| g.direct.is_none()) {
                section_label(ui, pal, "Groups", None);
            }
            for group in groups.iter().filter(|g| g.direct.is_none()) {
                ui.push_id(&group.id, |ui| {
                    if ui
                        .selectable_label(false, egui::RichText::new(&group.name).strong())
                        .clicked()
                    {
                        jump = Some(Jump::Group(group.id.clone()));
                    }
                    for channel in &group.channels {
                        let (selected, label) = match channel.kind {
                            ChannelKind::Text => (
                                self.chat.selected(&channel.id),
                                channel_label(&channel.name, channel.unread, channel.mentions),
                            ),
                            ChannelKind::Voice if group.voice_enabled == Some(true) => (
                                self.voice.destination(group, channel) == Destination::Current,
                                format!("Voice · {}", channel.name),
                            ),
                            ChannelKind::Voice => continue,
                        };
                        if ui
                            .push_id((&channel.id, "jump"), |ui| {
                                ui.selectable_label(selected, label)
                            })
                            .inner
                            .clicked()
                        {
                            jump = Some(Jump::Channel(group.id.clone(), channel.id.clone()));
                        }
                        if channel.kind == ChannelKind::Voice {
                            ui.indent(&channel.id, |ui| {
                                if selected && self.voice.joined_roster(ui, contacts) {
                                    return;
                                }
                                for m in group.members.iter().filter(|m| listed_in(m, &channel.id))
                                {
                                    ui.colored_label(
                                        pal.green,
                                        contacts.name_of(&m.code).unwrap_or(&m.code),
                                    );
                                }
                            });
                        }
                    }
                    let online = group.members.iter().filter(|m| visible_online(m));
                    let count = online.clone().count();
                    if count != 0 {
                        egui::CollapsingHeader::new(format!("Online ({count})"))
                            .id_salt("online")
                            .show(ui, |ui| {
                                for m in online {
                                    ui.colored_label(
                                        pal.green,
                                        contacts.name_of(&m.code).unwrap_or(&m.code),
                                    );
                                }
                            });
                    }
                });
            }
        });
        jump
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use clarity_protocol::{
        DirectConversation, GroupChannel, GroupMember, GroupRole, GroupSnapshot,
    };

    fn group() -> GroupSnapshot {
        let channel = |id: &str, kind| GroupChannel {
            id: id.into(),
            name: id.into(),
            kind,
            unread: Some(2),
            mentions: None,
            alert_revision: None,
            notification_mode: None,
        };
        let member = |code: &str, blocked| GroupMember {
            code: code.into(),
            role: GroupRole::Member,
            online: true,
            blocked,
            voice_channel_id: Some("Lounge".into()),
        };
        GroupSnapshot {
            id: "id".into(),
            name: "Friends".into(),
            direct: None,
            voice_enabled: Some(true),
            show_voice: None,
            show_presence: false,
            bans: vec![],
            invites: vec![],
            members: vec![member("visible", false), member("hidden", true)],
            channels: vec![
                channel("general", ChannelKind::Text),
                channel("Lounge", ChannelKind::Voice),
            ],
        }
    }

    fn panel(group: GroupSnapshot) -> Groups {
        Groups {
            view: View::Roster {
                groups: vec![group],
                due: std::time::Instant::now(),
                held: None,
            },
            ..Default::default()
        }
    }

    fn draw(
        groups: &mut Groups,
        ctx: &egui::Context,
        events: Vec<egui::Event>,
    ) -> (Option<Jump>, Vec<(String, egui::Pos2)>) {
        let mut jump = None;
        let mut output = ctx.run_ui(
            egui::RawInput {
                events,
                ..Default::default()
            },
            |ui| {
                ui.set_width(196.);
                jump = groups.sidebar(ui, &Palette::clarity(), &Contacts::default());
            },
        );
        output.textures_delta.clear();
        let labels = output
            .shapes
            .into_iter()
            .filter_map(|shape| match shape.shape {
                egui::Shape::Text(t) => {
                    Some((t.galley.text().to_owned(), t.pos + egui::vec2(3., 5.)))
                }
                _ => None,
            })
            .collect();
        (jump, labels)
    }

    fn context() -> egui::Context {
        let ctx = egui::Context::default();
        crate::theme::install_fonts(&ctx);
        ctx
    }

    fn click(groups: &mut Groups, label: &str) -> Jump {
        try_click(groups, &context(), label).unwrap()
    }

    fn try_click(groups: &mut Groups, ctx: &egui::Context, label: &str) -> Option<Jump> {
        let (_, labels) = draw(groups, ctx, vec![]);
        let pos = labels
            .iter()
            .find(|(text, _)| text == label)
            .unwrap_or_else(|| panic!("{labels:?}"))
            .1;
        let button = |pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        draw(
            groups,
            ctx,
            vec![egui::Event::PointerMoved(pos), button(true), button(false)],
        )
        .0
    }

    #[test]
    fn sidebar_targets_only_the_chosen_group_and_channel_and_never_joins_voice() {
        let mut groups = panel(group());
        assert!(click(&mut groups, "Friends").group("id"));
        let jump = click(&mut groups, "# general  ·  2 unread");
        assert!(jump.channel("id", "general"));
        assert!(!jump.channel("other", "general"));
        jump.focus(&[], &mut groups.chat);
        assert!(!groups.chat.selected("general"));
        jump.focus(&[group()], &mut groups.chat);
        assert!(groups.chat.selected("general"));
        let voice = click(&mut groups, "Voice · Lounge");
        assert!(voice.channel("id", "Lounge"));
        voice.focus(&[group()], &mut groups.chat);
        assert!(groups.chat.selected("general"));
        assert!(groups.voice.can_join());
    }

    #[test]
    fn sidebar_stays_usable_during_a_timed_read() {
        let mut groups = panel(group());
        let (_reply, rx) = tokio::sync::oneshot::channel();
        assert!(groups.view.refresh(std::time::Instant::now(), rx));
        assert!(click(&mut groups, "# general  ·  2 unread").channel("id", "general"));
        let View::Refreshing { mode, .. } = &mut groups.view else {
            panic!("the read is still pending");
        };
        *mode = RefreshMode::ReloadLatest;
        let ctx = context();
        assert!(try_click(&mut groups, &ctx, "# general  ·  2 unread").is_none());
    }

    #[test]
    fn sidebar_limits_voice_visibility_and_clears_on_hide() {
        let mut groups = panel(group());
        let ctx = context();
        let (_, labels) = draw(&mut groups, &ctx, vec![]);
        assert!(labels.iter().any(|(text, _)| text == "visible"));
        assert!(!labels.iter().any(|(text, _)| text == "hidden"));
        groups.hide();
        assert!(draw(&mut groups, &ctx, vec![]).1.is_empty());
    }

    #[test]
    fn only_active_unblocked_directs_open_writable_history() {
        let mut dm = group();
        dm.channels.truncate(1);
        dm.members.truncate(1);
        dm.direct = Some(DirectConversation {
            peer: "friend".into(),
            state: DirectState::Active,
            ended_at: None,
        });
        let jump = click(&mut panel(dm.clone()), "friend  ·  2 unread");
        assert!(jump.channel("id", "general"));
        dm.members[0].blocked = true;
        let mut blocked = panel(dm.clone());
        jump.focus(std::slice::from_ref(&dm), &mut blocked.chat);
        assert!(!blocked.chat.selected("general"));
        let (_, labels) = draw(&mut blocked, &context(), vec![]);
        assert!(!labels.iter().any(|(text, _)| text.contains("friend")));
        dm.members[0].blocked = false;
        dm.direct.as_mut().unwrap().state = DirectState::Archived;
        assert!(click(&mut panel(dm), "friend · Archive").group("id"));
    }
}
