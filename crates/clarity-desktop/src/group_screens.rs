use super::{Peer, RemoteScreen, VoiceCommand, VoicePeer, Volume, WATCH_LIMIT};
use clarity_client::voice::{ScreenQuality, ScreenStats};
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

#[derive(Clone)]
pub(super) struct Display {
    placement: Placement,
    texture: Option<egui::TextureHandle>,
    sound: Volume,
}

impl Display {
    pub(super) fn restore(previous: Option<&Peer>, next: &RemoteScreen) -> Self {
        let level = match next {
            RemoteScreen::Watching { volume, .. } => *volume,
            _ => 100,
        };
        if let Some(peer) = previous
            && let RemoteScreen::Watching {
                sid,
                frames,
                audio: old,
                volume,
                ..
            } = &peer.member.screen
            && let RemoteScreen::Watching {
                sid: new,
                frames: sink,
                paused,
                audio,
                ..
            } = next
            && sid == new
            && Arc::ptr_eq(frames, sink)
        {
            let mut display = peer.display.clone();
            if old != audio || *volume != level {
                display.sound.restore(f64::from(level) / 100.0);
            }
            if *paused {
                display.texture = None;
                sink.lock().expect("screen frames").take();
            }
            return display;
        }
        Self {
            placement: Placement::Inline,
            texture: None,
            sound: Volume::Playing(level),
        }
    }

    fn audio_controls(&mut self, ui: &mut egui::Ui, member: &VoicePeer) -> Option<VoiceCommand> {
        let RemoteScreen::Watching {
            audio: Some(track),
            frames,
            ..
        } = &member.screen
        else {
            return None;
        };
        ui.push_id((Arc::as_ptr(frames), track), |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label("Screen audio");
                let muted = matches!(self.sound, Volume::Muted(_));
                let mut value = self.sound.percent();
                let slider = ui.add_enabled(
                    !muted,
                    egui::Slider::new(&mut value, 0..=100).show_value(false),
                );
                ui.label(format!("{value}%"));
                let level = if ui
                    .button(if muted {
                        "Unmute screen"
                    } else {
                        "Mute screen"
                    })
                    .clicked()
                {
                    self.sound.toggle()
                } else if slider.changed() || matches!(self.sound, Volume::Dragging(_)) {
                    self.sound.set(value, slider.dragged())?
                } else {
                    return None;
                };
                Some(VoiceCommand::ScreenVolume {
                    peer: member.clone(),
                    percent: (level * 100.0).round() as u16,
                })
            })
            .inner
        })
        .inner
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
            ..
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

fn readout(stats: &ScreenStats) -> String {
    let mut text = format!(
        "{}×{} · {} fps · {} kbps",
        stats.width, stats.height, stats.fps, stats.kbps
    );
    if let Some(loss) = stats.loss {
        text.push_str(&format!(" · {:.1}% loss", loss.fraction() * 100.0));
    }
    text
}

fn quality_controls(ui: &mut egui::Ui, member: &VoicePeer) -> Option<VoiceCommand> {
    let RemoteScreen::Watching {
        quality,
        startup,
        stats,
        paused,
        frames,
        ..
    } = &member.screen
    else {
        return None;
    };
    let saving = matches!(quality, ScreenQuality::Saving);
    let change = ui
        .push_id(("quality", Arc::as_ptr(frames)), |ui| {
            ui.horizontal_wrapped(|ui| {
                let auto = ui.selectable_label(!saving, "Auto");
                let low = ui
                    .selectable_label(saving, "Save bandwidth")
                    .on_hover_text("Request a smaller video layer when available");
                ((saving && auto.clicked()) || (!saving && low.clicked())).then(|| {
                    VoiceCommand::ScreenQuality {
                        peer: member.clone(),
                        save: !saving,
                    }
                })
            })
            .inner
        })
        .inner;
    if !paused {
        if matches!(startup, clarity_client::voice::FirstFrame::Refreshing) {
            ui.small("Restarting video…");
        }
        if let ScreenQuality::Limited { speech, .. } = quality {
            ui.small(if *speech {
                "Reduced to protect voice"
            } else {
                "Reduced after video loss"
            });
        }
        if let Some(stats) = stats
            && stats.width > 0
            && stats.height > 0
        {
            ui.small(readout(stats));
        }
    }
    change
}

pub(super) fn gallery(
    ui: &mut egui::Ui,
    peers: &mut [Peer],
    mut send: impl FnMut(VoiceCommand) -> bool,
) -> Option<usize> {
    let mut screens = peers
        .iter_mut()
        .filter(|peer| matches!(peer.member.screen, RemoteScreen::Watching { .. }))
        .take(WATCH_LIMIT)
        .collect::<Vec<_>>();
    let count = screens.len();
    if count > 0 {
        ui.small(format!(
            "Watching {count} of {WATCH_LIMIT} possible screens."
        ));
        ui.columns(count, |columns| {
            for (column, peer) in columns.iter_mut().zip(&mut screens) {
                peer.display.show(column, &peer.member);
                if let Some(command) = quality_controls(column, &peer.member)
                    && !send(command)
                {
                    return None;
                }
                if let Some(command) = peer.display.audio_controls(column, &peer.member)
                    && !send(command)
                {
                    return None;
                }
            }
            Some(())
        })?;
    }
    Some(count)
}

pub(super) fn status(screen: &RemoteScreen) -> Option<&'static str> {
    let paused = match screen {
        RemoteScreen::None => return None,
        RemoteScreen::Available { paused, .. } | RemoteScreen::Watching { paused, .. } => *paused,
    };
    Some(if paused {
        "Screen paused"
    } else {
        "Sharing screen"
    })
}

pub(super) fn controls(ui: &mut egui::Ui, peer: &VoicePeer, space: bool) -> Option<VoiceCommand> {
    ui.label(status(&peer.screen)?);
    let enable = matches!(peer.screen, RemoteScreen::Available { .. });
    let button = egui::Button::new(if enable { "Watch" } else { "Stop watching" });
    ui.add_enabled(!enable || space, button)
        .clicked()
        .then(|| VoiceCommand::Watch {
            peer: peer.clone(),
            enable,
        })
}

#[cfg(all(test, any(windows, target_os = "linux")))]
#[path = "group_popout_test.rs"]
mod popout;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::groups::group_voice::{RemoteMic, roster};

    #[test]
    fn readout_omits_unknown_loss_and_keeps_small_percentages() {
        let mut stats = ScreenStats {
            width: 640,
            height: 360,
            decoded_frames: 52,
            fps: 26,
            kbps: 980,
            loss: None,
        };
        assert_eq!(readout(&stats), "640×360 · 26 fps · 980 kbps");
        stats.loss = clarity_client::voice::PacketLoss::new(7, 1000);
        assert_eq!(readout(&stats), "640×360 · 26 fps · 980 kbps · 0.7% loss");
    }

    #[test]
    fn late_audio_preserves_mic_activity_and_replacement_cancels_only_the_screen_drag() {
        let frames = clarity_client::FrameSink::default();
        let peer = |audio: Option<&str>, volume| VoicePeer {
            sid: "participant".into(),
            code: "friend".into(),
            microphone: RemoteMic::Open,
            screen: RemoteScreen::Watching {
                startup: Default::default(),
                sid: "video".into(),
                quality: ScreenQuality::Auto,
                stats: None,
                paused: false,
                frames: frames.clone(),
                audio: audio.map(str::to_owned),
                volume,
            },
        };
        let mut rows = roster(&[], vec![peer(None, 100)]);
        rows[0].activity.sample(std::time::Instant::now());
        rows[0].volume = Volume::Muted(80);
        let mut first = roster(&rows, vec![peer(Some("one"), 60)]);
        assert_eq!(first[0].activity, rows[0].activity);
        assert_eq!(first[0].display.sound, Volume::Playing(60));
        assert_eq!(first[0].display.sound.set(23, true), None);
        first[0].display.placement = Placement::Window;
        let mut update = peer(Some("one"), 60);
        let RemoteScreen::Watching { quality, stats, .. } = &mut update.screen else {
            unreachable!()
        };
        *quality = ScreenQuality::Limited {
            speech: true,
            healthy: 0,
        };
        *stats = Some(ScreenStats {
            width: 320,
            height: 180,
            decoded_frames: 20,
            fps: 10,
            kbps: 400,
            loss: clarity_client::voice::PacketLoss::new(65, 1000),
        });
        let during = roster(&first, vec![update]);
        assert!(during[0].display.placement == Placement::Window);
        assert_eq!(during[0].activity, first[0].activity);
        assert_eq!(during[0].display.sound, Volume::Dragging(23));
        let mut next = roster(&during, vec![peer(Some("two"), 60)]);
        assert_eq!(next[0].display.sound, Volume::Playing(60));
        assert_eq!(next[0].display.sound.toggle(), 0.0);
        let removed = roster(&next, vec![peer(None, 0)]);
        let mut returned = roster(&removed, vec![peer(Some("three"), 0)]);
        assert_eq!(returned[0].display.sound, Volume::Muted(60));
        assert_eq!(returned[0].display.sound.toggle(), 0.6);
        assert_eq!(returned[0].volume, Volume::Muted(80));
    }

    pub(super) fn peer(sid: &str) -> VoicePeer {
        VoicePeer {
            sid: sid.into(),
            code: sid.into(),
            microphone: RemoteMic::Silent,
            screen: RemoteScreen::Watching {
                startup: Default::default(),
                sid: format!("video-{sid}"),
                quality: ScreenQuality::Auto,
                stats: None,
                audio: Some(format!("audio-{sid}")),
                volume: 100,
                paused: false,
                frames: Arc::new(std::sync::Mutex::new(Some(clarity_client::VideoFrame {
                    width: 2,
                    height: 1,
                    data: vec![255; 8],
                }))),
            },
        }
    }

    #[test]
    fn roster_reports_sharing_and_pause_regardless_of_subscription() {
        assert_eq!(status(&RemoteScreen::None), None);
        let mut watched = peer("alice").screen;
        for paused in [false, true] {
            let available = RemoteScreen::Available {
                sid: "screen".into(),
                paused,
                audio: None,
            };
            let RemoteScreen::Watching { paused: flag, .. } = &mut watched else {
                panic!()
            };
            *flag = paused;
            let expected = if paused {
                "Screen paused"
            } else {
                "Sharing screen"
            };
            assert_eq!(status(&available), Some(expected));
            assert_eq!(status(&watched), Some(expected));
        }
    }

    #[test]
    fn simultaneous_screens_upload_separate_textures_and_pause_clears_only_one() {
        let mut first = peer("alice");
        let second = peer("bob");
        let mut rows = roster(&[], vec![first.clone(), second.clone()]);
        let ctx = egui::Context::default();
        let mut output = ctx.run_ui(Default::default(), |ui| {
            assert_eq!(
                gallery(ui, &mut rows, |_| panic!("unexpected command")),
                Some(2)
            )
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
                startup: Default::default(),
                sid: "video".into(),
                quality: ScreenQuality::Auto,
                stats: None,
                audio: None,
                volume: 100,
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
