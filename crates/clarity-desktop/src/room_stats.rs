//! The Stats tab: everything technical about the room, and a report of it without any names.

use std::time::Instant;

use clarity_client::{OutgoingAudio, SharingGap};
use clarity_protocol::SharingState;
use eframe::egui::{
    self, Align, Color32, CornerRadius, FontId, Layout, Pos2, Rect, Sense, Stroke, StrokeKind, Ui,
    UiBuilder, WidgetInfo, WidgetType, pos2, vec2,
};

use super::room_people::{ceiling, inset, watching};
use crate::groups::Roster;
use crate::host::{PresenterView, RoomSound};
use crate::icons::Icon;
use crate::share_check::Gap;
use crate::state::{AppState, BitrateHistory, Session, ViewerCard};
use crate::theme::{CARD_RADIUS, Palette, mono};
use crate::ui::{Button, Tone, keyed, mono_text, note, plain, saved_to, section, text};
use crate::watch::ViewerView;

/// Unknown yet.
const NONE: &str = "—";

pub(super) fn show(ui: &mut Ui, pal: &Palette, state: &mut AppState, people: &Roster) {
    ui.spacing_mut().item_spacing.y = 0.0;
    match &state.session {
        Session::None => return,
        Session::Hosting { view, .. } => sending(ui, pal, state, view, people),
        Session::Watching { view, .. } => receiving(ui, pal, state, view),
    }
    report(ui, pal, state);
}

fn sending(ui: &mut Ui, pal: &Palette, state: &AppState, view: &PresenterView, people: &Roster) {
    let viewers = watching(view, people.names(&state.store));
    let total: u32 = viewers.iter().filter_map(|(.., v)| v.bitrate_kbps).sum();
    let sent = &view.bitrate_history;
    sparkline(
        ui,
        pal,
        "Sent, last minute",
        sent,
        sent.until(view.running()),
    );
    table(ui, pal, "All viewers", |rows| {
        rows.add("Sending", megabits(Some(total)));
        rows.add("Picture", resolution(view.pixels()));
        rows.add("Most for each viewer", megabits(Some(ceiling(state, view))));
        rows.add("Route", route(state).to_owned());
        rows.add("Sound", sound(&view.sound));
        if let Some(reason) = view.problem.as_ref().and_then(|p| p.reason.as_ref()) {
            rows.warn("Last problem", reason.clone());
        }
        match state.room.check.gap() {
            Some(Gap::Part(SharingGap::Missing(_, element))) => {
                rows.warn("Missing element", (*element).to_owned());
            }
            Some(Gap::Part(SharingGap::Blocked(_, element))) => {
                rows.warn("Blocked element", (*element).to_owned());
            }
            Some(Gap::Part(SharingGap::Runtime(reason))) => rows.warn("GStreamer", reason.clone()),
            Some(Gap::Desktop) | None => {}
        }
    });
    for (peer_id, name, viewer) in viewers {
        ui.push_id(peer_id, |ui| {
            table(ui, pal, name, |rows| viewer_rows(rows, viewer));
        });
    }
}

fn viewer_rows(rows: &mut Rows, viewer: &ViewerCard) {
    rows.add("Video", viewer.codec.clone().unwrap_or(NONE.to_owned()));
    rows.add("Receiving", megabits(viewer.bitrate_kbps));
    if viewer.target_kbps > 0 {
        rows.add("Aiming for", megabits(Some(viewer.target_kbps)));
    }
    if let Some(kbps) = viewer.audio_target_kbps {
        rows.add("Sound", format!("{kbps} kb/s"));
    }
    rows.add("Round trip", millis(viewer.round_trip_ms));
    rows.loss(loss(viewer.packets_lost, viewer.packets_sent));
}

fn receiving(ui: &mut Ui, pal: &Palette, state: &AppState, view: &ViewerView) {
    let received = &view.bitrate_history;
    sparkline(
        ui,
        pal,
        "Received, last minute",
        received,
        received.until(!view.ended()),
    );
    table(ui, pal, "Picture", |rows| {
        rows.add("Receiving", megabits(view.bitrate_kbps));
        rows.add("Size", resolution(view.pixels()));
        rows.add("Video", view.codec.clone().unwrap_or(NONE.to_owned()));
        let rate = view.fps.map(|fps| format!("{fps:.0} per second"));
        rows.add("Frames", rate.unwrap_or(NONE.to_owned()));
        // Today only who sends a picture can measure it.
        if view.round_trip_ms.is_some() {
            rows.add("Round trip", millis(view.round_trip_ms));
        }
        rows.loss(loss(view.packets_lost, view.packets_received));
        rows.add("Route", route(state).to_owned());
        if let Some(id) = &view.room_code {
            rows.add("Room ID", id.clone());
        }
    });
    let audio = view.audio;
    if audio == Default::default() {
        return;
    }
    table(ui, pal, "Sound", |rows| {
        let count = |amount: Option<String>| amount.unwrap_or(NONE.to_owned());
        rows.add(
            "Lost packets",
            count(audio.packets_lost.map(|n| n.to_string())),
        );
        rows.add(
            "Jitter",
            count(audio.jitter_ms.map(|ms| format!("{ms:.1} ms"))),
        );
        let filled = audio.concealed_samples.map(|n| format!("{n} samples"));
        rows.add("Filled in", count(filled));
        rows.add("Gaps over 200 ms", count(audio.gaps.map(|n| n.to_string())));
        if let Some(issue) = view.audio_history.issue(Instant::now()) {
            rows.warn("Now", issue.to_owned());
        }
    });
}

fn megabits(kbps: Option<u32>) -> String {
    kbps.map_or(NONE.to_owned(), |kbps| {
        format!("{:.1} Mb/s", f64::from(kbps) / 1000.0)
    })
}

fn millis(ms: Option<f64>) -> String {
    ms.map_or(NONE.to_owned(), |ms| format!("{ms:.0} ms"))
}

fn resolution(pixels: Option<(u32, u32)>) -> String {
    pixels.map_or(NONE.to_owned(), |(w, h)| format!("{w} × {h}"))
}

fn route(state: &AppState) -> &'static str {
    match state.store.settings.always_relay {
        true => "Through the relay",
        false => "Direct if possible",
    }
}

fn sound(sound: &RoomSound) -> String {
    let RoomSound::On { heard, .. } = sound else {
        return "Off".to_owned();
    };
    let level = heard.as_ref().and_then(OutgoingAudio::dbfs);
    match (heard, level) {
        (Some(OutgoingAudio::Off), _) => "Off".to_owned(),
        (Some(OutgoingAudio::Unavailable(reason)), _) => reason.clone(),
        (Some(_), Some(level)) => format!("{level} dBFS"),
        (_, None) | (None, _) => NONE.to_owned(),
    }
}

/// Packet loss in percent, once anything was sent.
pub(super) fn loss(lost: Option<i64>, total: Option<u64>) -> Option<f64> {
    match (lost, total) {
        // The count of a receiver report can drop below zero.
        (Some(lost), Some(total)) if total > 0 => Some(lost.max(0) as f64 / total as f64 * 100.0),
        _ => None,
    }
}

/// Enough loss to see in the picture.
pub(super) fn is_high(percent: f64) -> bool {
    percent >= 1.0
}

/// The rows of a [`table`].
struct Rows<'a> {
    ui: &'a mut Ui,
    pal: &'a Palette,
}

impl Rows<'_> {
    fn add(&mut self, name: &str, value: String) {
        self.row(name, &value, self.pal.text_bright);
    }

    fn warn(&mut self, name: &str, value: String) {
        self.row(name, &value, self.pal.amber);
    }

    fn loss(&mut self, percent: Option<f64>) {
        let words = percent.map_or(NONE.to_owned(), |percent| format!("{percent:.1}%"));
        match percent.is_some_and(is_high) {
            true => self.warn("Loss", words),
            false => self.add("Loss", words),
        }
    }

    /// A value that is too long for the line, such as a reason, goes below its name.
    fn row(&mut self, name: &str, value: &str, color: Color32) {
        const HEIGHT: f32 = 26.0;
        const PAD: f32 = 8.0;
        let ui = &mut *self.ui;
        let font = FontId::new(12.0, mono());
        let line = ui.painter().layout_no_wrap(value.to_owned(), font, color);
        let name = plain(text(name, 12.5, self.pal.text_muted));
        let bounds = Rect::from_min_size(
            ui.cursor().min + vec2(PAD, 0.0),
            vec2(ui.available_width() - 2.0 * PAD, HEIGHT),
        );
        if line.size().x <= bounds.width() - 130.0 {
            ui.allocate_space(vec2(ui.available_width(), HEIGHT));
            let side = |layout| UiBuilder::new().max_rect(bounds).layout(layout);
            let start = Layout::left_to_right(Align::Center);
            ui.new_child(side(start)).add(name);
            let end = Layout::right_to_left(Align::Center);
            ui.new_child(side(end))
                .add(egui::Label::new(mono_text(value, 12.0, color)));
            return;
        }
        let inset = egui::Frame::NONE.inner_margin(egui::Margin::symmetric(PAD as i8, 5));
        inset.show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            ui.add(name);
            ui.add(egui::Label::new(mono_text(value, 12.0, color)).wrap());
        });
    }
}

fn table(ui: &mut Ui, pal: &Palette, title: &str, add: impl FnOnce(&mut Rows)) {
    ui.add_space(12.0);
    section(ui, pal, title, |_| ());
    add(&mut Rows { ui, pal });
}

/// How much went over the wire in the minute before `now`, which is the right edge.
fn sparkline(ui: &mut Ui, pal: &Palette, name: &str, history: &BitrateHistory, now: Instant) {
    const HEIGHT: f32 = 88.0;
    let size = vec2(ui.available_width(), HEIGHT);
    let (rect, response) = ui.allocate_exact_size(size, Sense::hover());
    let samples = history.samples();
    let peak = samples.iter().map(|(_, kbps)| *kbps).max().unwrap_or(0);
    let words = format!("{name}, up to {}", megabits(Some(peak)));
    response.widget_info(|| WidgetInfo::labeled(WidgetType::Image, true, &words));
    let painter = ui.painter().with_clip_rect(rect);
    painter.rect(
        rect,
        CornerRadius::same(CARD_RADIUS),
        pal.input,
        Stroke::new(1.0, pal.border),
        StrokeKind::Inside,
    );
    let font = FontId::proportional(12.0);
    let start = rect.left_top() + vec2(12.0, 8.0);
    painter.text(start, egui::Align2::LEFT_TOP, name, font, pal.text_muted);
    if samples.len() < 2 {
        return;
    }
    let end = rect.right_top() + vec2(-12.0, 8.0);
    let font = FontId::new(12.0, mono());
    let most = format!("up to {}", megabits(Some(peak)));
    painter.text(end, egui::Align2::RIGHT_TOP, most, font, pal.text_dim);
    let window = BitrateHistory::WINDOW.as_secs_f32();
    let inside = rect.shrink(1.0);
    let plot = inside.with_min_y(rect.top() + 32.0);
    // What is older than the window runs out of the card at the left.
    let painter = painter.with_clip_rect(inside);
    let age = |at: &Instant| now.saturating_duration_since(*at).as_secs_f32();
    let mut points: Vec<Pos2> = samples
        .iter()
        .map(|(at, kbps)| {
            let share = *kbps as f32 / peak.max(1) as f32;
            pos2(
                plot.right() - age(at) / window * plot.width(),
                plot.bottom() - share * plot.height(),
            )
        })
        .collect();
    // A measurement stands until the next one.
    if let (Some((at, _)), Some(last)) = (samples.back(), points.last().copied())
        && age(at) < 3.0
    {
        points.push(pos2(plot.right(), last.y));
    }
    // One mesh, because egui softens the edges of every filled shape. It fades out towards the
    // round corners at the bottom, which would not cut it.
    let fill = pal.accent.gamma_multiply(0.32);
    let mut area = egui::Mesh::default();
    for (index, point) in points.iter().enumerate() {
        area.colored_vertex(*point, fill);
        area.colored_vertex(pos2(point.x, plot.bottom()), Color32::TRANSPARENT);
        if let Some(last) = (2 * index as u32).checked_sub(2) {
            area.add_triangle(last, last + 1, last + 2);
            area.add_triangle(last + 1, last + 2, last + 3);
        }
    }
    painter.add(area);
    painter.add(egui::Shape::line(points, Stroke::new(1.5, pal.accent)));
}

fn report(ui: &mut Ui, pal: &Palette, state: &mut AppState) {
    ui.add_space(20.0);
    ui.spacing_mut().item_spacing.y = 8.0;
    let save = Button::new("Save report").icon(Icon::Download).full_width();
    if keyed(ui, "save", |ui| save.show(ui, pal)).clicked() {
        state.room.report = Some(write_report(state));
    }
    inset(ui, |ui| match &state.room.report {
        None => note(
            ui,
            pal,
            Tone::Info,
            "Only measurements. No names, links or room ID.",
        ),
        Some(Ok(path)) => saved_to(ui, pal, path),
        Some(Err(error)) => note(ui, pal, Tone::Error, error),
    });
}

/// Writes the redacted report to the configured Downloads folder.
fn write_report(state: &AppState) -> super::room_layout::Report {
    let force_relay = state.store.settings.always_relay;
    let report = match &state.session {
        Session::Hosting { view, .. } => presenter_report(view, force_relay),
        Session::Watching { view, .. } => viewer_report(view, force_relay),
        Session::None => return Err("There is no room to report on.".to_owned()),
    };
    let body = serde_json::to_vec_pretty(&report).map_err(|error| error.to_string())?;
    crate::downloads::save(crate::downloads::Export::Report, &body)
        .map(|path| path.display().to_string())
        .map_err(|error| {
            format!("Couldn't save the report. Check your Downloads folder. ({error})")
        })
}

fn sharing_label(sharing: SharingState) -> &'static str {
    match sharing {
        SharingState::Idle => "idle",
        SharingState::Live => "live",
        SharingState::Paused => "paused",
    }
}

fn history(history: &BitrateHistory) -> Vec<u32> {
    history.samples().iter().map(|(_, kbps)| *kbps).collect()
}

/// Both roles export measurements without room codes, URLs or viewer names.
fn presenter_report(view: &PresenterView, force_relay: bool) -> serde_json::Value {
    serde_json::json!({
        "role": "presenter",
        "sharing": view.sharing().map(sharing_label),
        "expiresInSeconds": view.countdown.as_ref().map(|c| c.remaining_seconds()),
        "forceRelay": force_relay,
        "viewers": view.viewers.values().map(|viewer| serde_json::json!({
            "connected": viewer.connected,
            "bitrateKbps": viewer.bitrate_kbps,
            "targetKbps": viewer.target_kbps,
            "audioTargetKbps": viewer.audio_target_kbps,
            "roundTripMs": viewer.round_trip_ms,
            "packetsLost": viewer.packets_lost,
            "packetsSent": viewer.packets_sent,
            "codec": viewer.codec,
        })).collect::<Vec<_>>(),
        "outgoingKbpsHistory": history(&view.bitrate_history),
    })
}

fn viewer_report(view: &ViewerView, force_relay: bool) -> serde_json::Value {
    serde_json::json!({
        "role": "viewer",
        "sharing": view.sharing.map(sharing_label),
        "connected": view.is_live(),
        "forceRelay": force_relay,
        "stream": {
            "resolution": view.pixels().map(|(w, h)| format!("{w}x{h}")),
            "fps": view.fps,
            "codec": view.codec,
            "bitrateKbps": view.bitrate_kbps,
            "roundTripMs": view.round_trip_ms,
            "packetsLost": view.packets_lost,
            "audioPacketsLost": view.audio.packets_lost,
            "audioJitterMs": view.audio.jitter_ms,
            "audioConcealedSamples": view.audio.concealed_samples,
            "audioDecodeGaps": view.audio.gaps,
            "audioDecodedBuffers": view.audio.decoded_buffers,
            "packetsReceived": view.packets_received,
        },
        "audioHistory": view.audio_history.report(Instant::now()),
        "incomingKbpsHistory": history(&view.bitrate_history),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::watch::{Presenter, WatchEnd, WatchPhase};
    use clarity_client::viewer::EndReason;

    #[test]
    fn reports_keep_metrics_without_viewer_names_peer_ids_or_room_codes() {
        let mut host = PresenterView::creating(4500);
        host.viewers.insert(
            "private-peer".into(),
            ViewerCard {
                name: "Private viewer".into(),
                friend_code: Some("private-code".into()),
                bitrate_kbps: Some(1234),
                ..Default::default()
            },
        );
        let presenter = presenter_report(&host, true);
        assert_eq!(presenter["viewers"][0]["bitrateKbps"], 1234);
        assert_eq!(presenter["forceRelay"], true);
        let mut guest = ViewerView::joining("https://example.org/r/private-room#private-secret");
        guest.room_code = Some("private-room".into());
        guest.presenter = Some(Presenter {
            code: "private-friend".into(),
            name: "Private presenter".into(),
        });
        guest.phase = WatchPhase::Ended(WatchEnd::Room(EndReason::Left));
        let viewer = viewer_report(&guest, false);
        assert_eq!(viewer["role"], "viewer");
        assert!(viewer["stream"].is_object());
        for report in [presenter, viewer] {
            assert!(report.get("room").is_none());
            assert!(!report.to_string().to_lowercase().contains("private"));
        }
    }

    #[test]
    fn loss_is_a_share_of_what_was_sent_and_flagged_from_one_percent() {
        assert_eq!(loss(None, None), None);
        assert_eq!(loss(Some(5), Some(0)), None);
        assert_eq!(loss(Some(0), Some(1000)), Some(0.0));
        let high = loss(Some(14), Some(1000)).unwrap();
        assert!((high - 1.4).abs() < 1e-9);
        assert!(is_high(high));
        assert!(!is_high(0.9));
        // A negative cumulative counter (RTCP quirk) clamps to zero.
        assert_eq!(loss(Some(-5), Some(1000)), Some(0.0));
    }
}
