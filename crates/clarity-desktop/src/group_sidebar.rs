//! The foreground Groups view owns the only roster and conversation.
//! Sidebar clicks are consumed against the current snapshot in the same frame.
use super::{
    Groups, RefreshMode, View,
    channel_chat::{Chat, channel_label, conversation_label},
    direct,
    group_voice::Destination,
    listed_in,
};
use crate::{theme::Palette, ui::section_label};
use clarity_identity::Contacts;
use clarity_protocol::{ChannelKind, DirectState, GroupSnapshot};

pub enum Jump {
    Group(String),
    Channel(String, String),
    JoinVoice(String, String),
}

impl Jump {
    pub(super) fn joins(
        &self,
        group: &GroupSnapshot,
        channel: &clarity_protocol::GroupChannel,
    ) -> bool {
        matches!(self, Self::JoinVoice(g,c) if g == &group.id && c == &channel.id)
            && group.direct.is_none()
            && group.voice_enabled == Some(true)
            && channel.kind == ChannelKind::Voice
    }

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
        let directory = !self.in_group();
        ui.scope(|ui| {
            // A timed read starts by itself, so it must not swallow a click.
            if matches!(&self.view, View::Refreshing { mode, .. } if !matches!(mode, RefreshMode::Timed(_)))
            {
                ui.disable();
            }
            ui.spacing_mut().item_spacing.y = 3.0;
            if directory && groups.iter().any(|g| g.direct.is_some()) {
                section_label(ui, pal, "Direct messages", None);
            }
            for group in groups.iter().filter(|_| directory) {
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

            for group in groups.iter().filter(|g| self.workspace.matches(&g.id)) {
                ui.push_id(&group.id, |ui| {
                    ui.add_space(6.0);

                    ui.spacing_mut().interact_size.y = 30.0;
                    if ui.add_sized([ui.available_width(),34.0], egui::Button::selectable(false, "").left_text(crate::ui::heading(&group.name, 16.0, pal.text_bright)).truncate())
                        .on_hover_text("Group details, members and invites")
                        .clicked()
                    {
                        jump = Some(Jump::Group(group.id.clone()));
                    }
                    for (kind,title) in [(ChannelKind::Text,"TEXT CHANNELS"),(ChannelKind::Voice,"VOICE CHANNELS")] {
                    if (kind == ChannelKind::Voice && group.voice_enabled != Some(true)) || !group.channels.iter().any(|c| c.kind == kind) {continue;}
                    ui.add_space(6.0);
                    ui.label(crate::ui::strong(title,11.0,pal.text_muted));
                    for channel in group.channels.iter().filter(|c| c.kind == kind) {
                        let (selected, label) = match channel.kind {
                            ChannelKind::Text => (
                                self.chat.selected(&channel.id),
                                channel_label(&channel.name, channel.unread, channel.mentions),
                            ),
                            ChannelKind::Voice if group.voice_enabled == Some(true) => (
                                self.voice.destination(group, channel) == Destination::Current,
                                format!("{} · {}", match self.voice.destination(group,channel) {
                                    Destination::Join => "Join", Destination::Switch => "Switch", Destination::Current => "In voice"
                                }, channel.name),
                            ),
                            ChannelKind::Voice => continue,
                        };
                        if ui
                            .push_id((&channel.id, "jump"), |ui| {
                                ui.add_sized([ui.available_width(),32.0], egui::Button::selectable(selected, "").left_text(&label).truncate())
                                    .on_hover_text(if kind == ChannelKind::Text || selected {label} else {format!("{label} muted. Switching leaves your current call. Leaving Groups ends voice.")})
                            })
                            .inner
                            .clicked()
                        {
                            if kind == ChannelKind::Voice {
                                if !selected { jump = Some(Jump::JoinVoice(group.id.clone(),channel.id.clone())); }
                            } else { jump = Some(Jump::Channel(group.id.clone(), channel.id.clone())); }
                        }
                        if channel.kind == ChannelKind::Voice {
                            ui.indent(&channel.id, |ui| {
                                if selected && self.voice.joined_roster(ui, contacts) {
                                    return;
                                }
                                for m in group.members.iter().filter(|m| listed_in(m, &channel.id))
                                {
                                    ui.horizontal(|ui| {
                                        crate::ui::status_dot(ui,7.0,pal.green);
                                        ui.add_space(6.0);
                                        ui.add(egui::Label::new(contacts.name_of(&m.code).unwrap_or(&m.code)).truncate());
                                    });
                                }
                            });
                        }
                    }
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
            workspace: if group.direct.is_none() {
                super::super::Workspace::Selected(group.id.clone())
            } else {
                Default::default()
            },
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
    fn voice_intent_targets_only_enabled_voice_and_preserves_chat() {
        let mut groups = panel(group());
        assert!(click(&mut groups, "Friends").group("id"));
        let jump = click(&mut groups, "# general  ·  2 unread");
        assert!(jump.channel("id", "general"));
        assert!(!jump.channel("other", "general"));
        jump.focus(&[], &mut groups.chat);
        assert!(!groups.chat.selected("general"));
        jump.focus(&[group()], &mut groups.chat);
        assert!(groups.chat.selected("general"));
        let voice = click(&mut groups, "Join · Lounge");
        let mut snapshot = group();
        let channel = snapshot
            .channels
            .iter()
            .find(|c| c.kind == ChannelKind::Voice)
            .unwrap()
            .clone();
        assert!(voice.joins(&snapshot, &channel));
        assert!(!voice.joins(&snapshot, &snapshot.channels[0]));
        snapshot.voice_enabled = Some(false);
        assert!(!voice.joins(&snapshot, &channel));
        snapshot.voice_enabled = Some(true);
        snapshot.id = "other".into();
        assert!(!voice.joins(&snapshot, &channel));
        voice.focus(&[group()], &mut groups.chat);
        assert!(groups.chat.selected("general"));
        assert!(groups.voice.can_join());
    }

    #[test]
    fn rail_selection_waits_for_access_and_limits_channels_to_one_group() {
        let mut app = Groups::default();
        let mut other = group();
        other.id = "another".into();
        other.channels[0].id = "second".into();
        other.channels[0].name = "different".into();
        let roster = vec![group(), other];
        app.open_group("id".into());
        assert!(!app.chat.selected("general"));
        app.confirm(&roster);
        assert!(app.chat.selected("general"));
        assert_eq!(app.icons().len(), 2);
        app.view = View::Roster {
            groups: roster.clone(),
            due: std::time::Instant::now(),
            held: None,
        };
        let labels = draw(&mut app, &context(), vec![]).1;
        assert!(!labels.iter().any(|(s, _)| s.contains("different")));
        app.open_group("another".into());
        assert!(app.chat.selected("second"));
        app.confirm(&roster[..1]);
        assert!(!app.in_group());
        app.open_group("id".into());
        app.directory();
        assert!(!app.in_group());
        app.hide();
        assert_eq!(app.icons().len(), 1);
        app.select(Some([2; 32]));
        assert!(app.icons().is_empty());
        app.open_group("unknown".into());
        app.confirm(&roster);
        assert!(!app.in_group());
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
