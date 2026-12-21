use super::{Peer, RemoteScreen, VoiceCommand, VoicePeer, WATCH_LIMIT};
use std::{sync::Arc, time::Duration};

/// Each subscription starts inline. Pop out opens an immediate viewport.
/// Closing the viewport or choosing Return restores inline playback.
/// Pause retains placement. Unsubscribe, replacement and recovery discard
/// the placement with the subscription, so late closes cannot affect it.
#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum Placement {
    #[default]
    Inline,
    Window,
}

impl Placement {
    fn toggle(self) -> Self {
        match self {
            Self::Inline => Self::Window,
            Self::Window => Self::Inline,
        }
    }
}

#[derive(Default, Clone)]
pub(super) struct Display {
    placement: Placement,
    texture: Option<egui::TextureHandle>,
}

impl Display {
    pub(super) fn restore(previous: Option<&Peer>, next: &RemoteScreen) -> Self {
        if let Some(peer) = previous
            && let RemoteScreen::Watching { sid, frames, .. } = &peer.member.screen
            && let RemoteScreen::Watching {
                sid: new,
                frames: sink,
                paused,
            } = next
            && sid == new
            && Arc::ptr_eq(frames, sink)
        {
            let mut display = peer.display.clone();
            if *paused {
                display.texture = None;
                sink.lock().expect("screen frames").take();
            }
            return display;
        }
        Self::default()
    }

    fn paint(&self, ui: &mut egui::Ui, paused: bool, bounds: egui::Vec2) {
        let (rect, _) = ui.allocate_exact_size(bounds, egui::Sense::hover());
        ui.painter().rect_filled(rect, 4.0, egui::Color32::BLACK);
        if !paused && let Some(texture) = &self.texture {
            let image = texture.size_vec2();
            let scale = (rect.width() / image.x).min(rect.height() / image.y);
            egui::Image::new(texture).paint_at(
                ui,
                egui::Rect::from_center_size(rect.center(), image * scale),
            );
        } else {
            ui.painter().text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                if paused {
                    "Screen paused"
                } else {
                    "Waiting for video..."
                },
                egui::FontId::proportional(14.0),
                egui::Color32::WHITE,
            );
        }
    }

    fn show(&mut self, ui: &mut egui::Ui, member: &VoicePeer) {
        let RemoteScreen::Watching {
            sid,
            paused,
            frames,
        } = &member.screen
        else {
            return;
        };
        if !paused {
            crate::ui::upload_frame(
                ui.ctx(),
                "group-screen",
                frames,
                &mut self.texture,
                &mut None,
            );
            ui.ctx().request_repaint_after(Duration::from_millis(16));
        }
        ui.horizontal_wrapped(|ui| {
            ui.monospace(&member.code);
            let action = match self.placement {
                Placement::Inline => "Pop out",
                Placement::Window => "Return",
            };
            if ui.button(action).clicked() {
                self.placement = self.placement.toggle();
            }
        });
        match self.placement {
            Placement::Inline => {
                let width = ui.available_width();
                self.paint(
                    ui,
                    *paused,
                    egui::vec2(width, (width * 9.0 / 16.0).min(210.0)),
                );
            }
            Placement::Window => {
                let close = ui.ctx().show_viewport_immediate(
                    egui::ViewportId::from_hash_of(("group-screen", sid, Arc::as_ptr(frames))),
                    egui::ViewportBuilder::default()
                        .with_title("Clarity | Shared screen")
                        .with_inner_size([960.0, 540.0]),
                    |ui, _| {
                        self.paint(ui, *paused, ui.available_size());
                        ui.input(|input| input.viewport().close_requested())
                    },
                );
                if close {
                    self.placement = self.placement.toggle();
                    ui.ctx().request_repaint();
                }
            }
        }
    }
}

pub(super) fn gallery(ui: &mut egui::Ui, peers: &mut [Peer]) -> usize {
    let mut screens = peers
        .iter_mut()
        .filter(|peer| matches!(peer.member.screen, RemoteScreen::Watching { .. }))
        .take(WATCH_LIMIT)
        .collect::<Vec<_>>();
    let count = screens.len();
    if count > 0 {
        ui.small(format!(
            "Watching {count} of {WATCH_LIMIT} possible screens. Video only."
        ));
        ui.columns(count, |columns| {
            for (column, peer) in columns.iter_mut().zip(&mut screens) {
                peer.display.show(column, &peer.member);
            }
        });
    }
    count
}

pub(super) fn controls(ui: &mut egui::Ui, peer: &VoicePeer, space: bool) -> Option<VoiceCommand> {
    let (enable, paused) = match &peer.screen {
        RemoteScreen::None => return None,
        RemoteScreen::Available { paused, .. } => (true, *paused),
        RemoteScreen::Watching { paused, .. } => (false, *paused),
    };
    ui.label(if paused {
        "Screen paused"
    } else {
        "Sharing screen"
    });
    let button = egui::Button::new(if enable { "Watch" } else { "Stop watching" });
    ui.add_enabled(!enable || space, button)
        .clicked()
        .then(|| VoiceCommand::Watch {
            peer: peer.clone(),
            enable,
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::groups::group_voice::{RemoteMic, roster};

    #[test]
    fn simultaneous_screens_upload_separate_textures_and_pause_clears_only_one() {
        let peer = |sid: &str| VoicePeer {
            sid: sid.into(),
            code: sid.into(),
            microphone: RemoteMic::Silent,
            screen: RemoteScreen::Watching {
                sid: format!("video-{sid}"),
                paused: false,
                frames: Arc::new(std::sync::Mutex::new(Some(clarity_client::VideoFrame {
                    width: 2,
                    height: 1,
                    data: vec![255; 8],
                }))),
            },
        };
        let mut first = peer("alice");
        let second = peer("bob");
        let mut rows = roster(&[], vec![first.clone(), second.clone()]);
        let ctx = egui::Context::default();
        let mut output = ctx.run_ui(Default::default(), |ui| {
            assert_eq!(gallery(ui, &mut rows), 2)
        });
        output.textures_delta.clear();
        let texture = |row: &Peer| row.display.texture.as_ref().unwrap().id();
        let second_id = texture(&rows[1]);
        assert_ne!(texture(&rows[0]), second_id);
        let RemoteScreen::Watching { paused, .. } = &mut first.screen else {
            unreachable!()
        };
        *paused = true;
        let refreshed = roster(&rows, vec![first, second]);
        assert!(refreshed[0].display.texture.is_none());
        assert_eq!(texture(&refreshed[1]), second_id);
    }

    #[test]
    fn popout_survives_pause_but_not_a_fresh_subscription() {
        let frames = clarity_client::FrameSink::default();
        let peer = |frames, paused| VoicePeer {
            sid: "peer".into(),
            code: "friend".into(),
            microphone: RemoteMic::Silent,
            screen: RemoteScreen::Watching {
                sid: "video".into(),
                paused,
                frames,
            },
        };
        let mut rows = roster(&[], vec![peer(frames.clone(), false)]);
        let display = &mut rows[0].display;
        assert!(display.placement == Placement::Inline);
        display.placement = display.placement.toggle();
        let paused = roster(&rows, vec![peer(frames.clone(), true)]);
        assert!(paused[0].display.placement == Placement::Window);
        let restored = roster(&paused, vec![peer(frames, false)]);
        assert!(restored[0].display.placement.toggle() == Placement::Inline);
        let replacement = roster(&restored, vec![peer(Default::default(), false)]);
        assert!(replacement[0].display.placement == Placement::Inline);
    }
}
