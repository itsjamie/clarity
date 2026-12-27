//! Screens that others share: the newest picture, its sound, and where it is
//! shown. Pages draw what `model` says.
use super::{
    CallAct, OnAir, Panel, Peer, RemoteScreen, Screen, VoiceCommand, Watched, call_screen,
    call_view::Notice, find,
};
use crate::{
    names::Names,
    placement::{Move, Placement},
    screen_tools,
    theme::Palette,
    ui::Motion,
    volume::Volume,
};
use clarity_client::voice::{ScreenQuality, ScreenStats};
use std::{sync::Arc, time::Instant};

#[derive(Clone)]
pub(super) struct Display {
    chosen: Instant,
    placement: Placement,
    picture: Motion,
    /// Of the last picture, because a paused screen has none and must not move the others.
    ratio: f32,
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
                display.picture = Motion::default();
                sink.clear();
            }
            return display;
        }
        Self {
            chosen: Instant::now(),
            placement: Placement::Stage,
            picture: Motion::default(),
            ratio: 16.0 / 9.0,
            sound: Volume::Playing(level),
        }
    }
}

pub(super) fn watching(screen: &RemoteScreen) -> bool {
    matches!(screen, RemoteScreen::Watching { .. })
}

pub(super) fn model(display: &Display, screen: &RemoteScreen) -> Screen {
    match screen {
        RemoteScreen::None => Screen::None,
        RemoteScreen::Available { paused, .. } => Screen::Offered { paused: *paused },
        RemoteScreen::Watching {
            startup,
            paused,
            audio,
            frames,
            quality,
            stats,
            ..
        } => Screen::Watched(Watched {
            stream: egui::Id::new((Arc::as_ptr(frames), audio)),
            chosen: display.chosen,
            paused: *paused,
            placement: display.placement,
            picture: display.picture.texture().cloned(),
            ratio: display.ratio,
            sound: audio.is_some().then_some(display.sound),
            saving: *quality == ScreenQuality::Saving,
            reduced: match quality {
                _ if *paused => None,
                ScreenQuality::Limited { speech: true, .. } => Some("Reduced to protect voice"),
                ScreenQuality::Limited { .. } => Some("Reduced after video loss"),
                _ => None,
            },
            restarting: !paused && startup.refreshing(),
            stats: stats.filter(|s| !paused && !s.unseen && s.width > 0 && s.height > 0),
        }),
    }
}

impl OnAir {
    /// The same in words, for a place without the pill.
    pub fn label(self) -> Option<&'static str> {
        match self {
            Self::No => None,
            Self::Live => Some("Sharing a screen"),
            Self::Paused => Some("Screen paused"),
        }
    }
}

impl Watched {
    /// The measured picture, for people who look for numbers.
    pub fn readout(&self) -> Option<String> {
        self.stats.as_ref().map(readout)
    }
}

fn readout(stats: &ScreenStats) -> String {
    let size = (stats.width, stats.height);
    let loss = stats.loss.map(|loss| loss.fraction() * 100.0);
    screen_tools::readout(size, Some(stats.fps), Some(stats.kbps), loss)
}

/// What the user can do with somebody's screen. None when it no longer
/// applies.
impl Peer {
    pub(super) fn watch(&self, enable: bool) -> Option<VoiceCommand> {
        let can = match self.member.screen {
            RemoteScreen::None => false,
            RemoteScreen::Available { .. } => enable,
            RemoteScreen::Watching { .. } => !enable,
        };
        can.then(|| VoiceCommand::Watch {
            peer: self.member.clone(),
            enable,
        })
    }

    fn place(&mut self, step: Move) {
        if watching(&self.member.screen) {
            self.display.placement = self.display.placement.after(step);
        }
    }

    pub(super) fn pop_out(&mut self) {
        let ratio = self.display.ratio;
        self.place(Move::PopOut { ratio });
    }

    pub(super) fn bring_back(&mut self) {
        self.place(Move::Back);
    }

    pub(super) fn keep_on_top(&mut self) {
        self.place(Move::KeepOnTop);
    }

    /// Takes the newest picture. Call it in the window that shows it.
    fn refresh(&mut self, ctx: &egui::Context) {
        if let RemoteScreen::Watching {
            paused: false,
            frames,
            ..
        } = &self.member.screen
        {
            self.display.picture.refresh(ctx, frames);
        }
        if let Some(texture) = self.display.picture.texture() {
            self.display.ratio = texture.aspect_ratio().clamp(0.25, 4.0);
        }
    }

    pub(super) fn save(&self, save: bool) -> Option<VoiceCommand> {
        let RemoteScreen::Watching { quality, .. } = &self.member.screen else {
            return None;
        };
        (save != (*quality == ScreenQuality::Saving)).then(|| VoiceCommand::ScreenQuality {
            peer: self.member.clone(),
            save,
        })
    }

    pub(super) fn screen_volume(&mut self, percent: u16, dragging: bool) -> Option<VoiceCommand> {
        self.has_sound().then_some(())?;
        let level = self.display.sound.set(percent.min(100), dragging)?;
        Some(self.screen_level(level))
    }

    pub(super) fn mute_screen(&mut self) -> Option<VoiceCommand> {
        self.has_sound().then_some(())?;
        let level = self.display.sound.toggle();
        Some(self.screen_level(level))
    }

    fn has_sound(&self) -> bool {
        matches!(
            self.member.screen,
            RemoteScreen::Watching { audio: Some(_), .. }
        )
    }

    fn screen_level(&self, level: f64) -> VoiceCommand {
        VoiceCommand::ScreenVolume {
            peer: self.member.clone(),
            percent: (level * 100.0).round() as u16,
        }
    }
}

/// Reserve a different corner for every floating picture. A pause or
/// roster reorder keeps it, and bringing it back frees only that corner.
fn available_corner(peers: &[Peer]) -> Option<egui::Align2> {
    use egui::Align2;
    [Align2::RIGHT_BOTTOM, Align2::LEFT_BOTTOM, Align2::RIGHT_TOP, Align2::LEFT_TOP]
        .into_iter()
        .find(|&corner| !peers.iter().any(|peer| {
            matches!(peer.display.placement, Placement::Window(window) if window.corner == Some(corner))
        }))
}

pub(super) fn picture_in_picture(peers: &mut [Peer], id: &str) {
    if let Some(corner) = available_corner(peers)
        && let Some(peer) = find(peers, id)
    {
        peer.place(Move::PictureInPicture {
            ratio: peer.display.ratio,
            corner,
        });
    }
}

/// Gives this person's screen the whole window of the app, or takes it back.
pub(super) fn full_screen(peers: &mut [Peer], id: &str) {
    let Some(peer) = find(peers, id) else { return };
    peer.place(Move::FullScreen);
    if peer.display.placement == Placement::Full {
        for other in peers.iter_mut().filter(|peer| peer.member.sid != id) {
            other.leave_full_screen();
        }
    }
}

impl Peer {
    fn leave_full_screen(&mut self) {
        if self.display.placement == Placement::Full {
            self.place(Move::Back);
        }
    }
}

/// Takes the newest picture of every screen that this page shows, and the next
/// one draws the app again. Pictures nobody looks at stay where they are, and
/// only the latest one is kept there.
fn take_pictures(ctx: &egui::Context, peers: &mut [Peer]) {
    let place = |peer: &Peer| peer.display.placement;
    let alone = peers.iter().any(|peer| place(peer) == Placement::Full);
    for peer in peers {
        if place(peer) == Placement::Full || (place(peer) == Placement::Stage && !alone) {
            peer.refresh(ctx);
        }
    }
}

/// Draws the screens that have a window of their own, and returns what was
/// chosen in each of them. Several windows may act in the same frame.
fn show_windows(
    ctx: &egui::Context,
    pal: &Palette,
    names: Names,
    peers: &mut [Peer],
    news: &[Notice],
) -> Vec<CallAct> {
    let mut actions = Vec::new();
    for peer in peers {
        let Placement::Window(window) = peer.display.placement else {
            continue;
        };
        let RemoteScreen::Watching { sid, frames, .. } = &peer.member.screen else {
            continue;
        };
        let id = (
            "group-screen",
            sid.clone(),
            Arc::as_ptr(frames),
            peer.display.chosen,
        );
        let name = names.of(&peer.member.code).to_owned();
        let title = format!("{name}'s screen");
        let (chosen, closed) = window.show(ctx, id, title, |ui| {
            peer.refresh(ui.ctx());
            // Who speaks is told on the page of the call.
            let who = peer.model(false, Instant::now());
            call_screen::window(ui, pal, &name, &who, news)
        });
        if closed {
            peer.bring_back();
            ctx.request_repaint();
        } else if let Some(act) = chosen {
            actions.push(act);
        }
    }
    actions
}

impl Panel {
    /// Call this before drawing the watched screens and your own on a page.
    pub(in crate::groups) fn refresh_screens(&mut self, ctx: &egui::Context) {
        if let Some(session) = self.session() {
            take_pictures(ctx, &mut session.peers);
            session.share.refresh(ctx);
        }
    }

    /// The windows of popped out screens, and what was chosen there. They stay
    /// open on every screen of the app, so every screen calls this. They can
    /// be all that somebody sees of the call, so they show the news too.
    pub(in crate::groups) fn windows(
        &mut self,
        ctx: &egui::Context,
        pal: &Palette,
        names: Names,
        news: &[Notice],
    ) -> Vec<CallAct> {
        let Some(session) = self.session() else {
            return Vec::new();
        };
        show_windows(ctx, pal, names, &mut session.peers, news)
    }

    /// A watched screen has the app's window to itself.
    pub(in crate::groups) fn full_screen(&self) -> bool {
        self.active().is_some_and(|(_, session)| {
            let mut peers = session.peers.iter();
            peers.any(|peer| peer.display.placement == Placement::Full)
        })
    }

    /// Back to the stage. False when no screen was full.
    pub(in crate::groups) fn leave_full_screen(&mut self) -> bool {
        let full = self.full_screen();
        if let Some(session) = self.session() {
            session.peers.iter_mut().for_each(Peer::leave_full_screen);
        }
        full
    }
}

#[cfg(all(test, any(windows, target_os = "linux")))]
#[path = "group_popout_test.rs"]
mod popout;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::groups::group_voice::{Port, RemoteMic, roster};
    use clarity_client::voice::{VoiceEvent, VoicePeer};

    #[test]
    fn readout_omits_unknown_loss_and_keeps_small_percentages() {
        let mut stats = ScreenStats {
            width: 640,
            height: 360,
            decoded_frames: 52,
            fps: 26,
            kbps: 980,
            ..Default::default()
        };
        assert_eq!(readout(&stats), "640×360 · 26 fps\n980 kbps");
        stats.loss = clarity_client::voice::PacketLoss::new(7, 1000);
        assert_eq!(readout(&stats), "640×360 · 26 fps\n980 kbps · 0.7% loss");
        // While nobody looks nothing is decoded, and 0 fps would look like a fault.
        for unseen in [false, true] {
            let mut screen = peer("alice").screen;
            let RemoteScreen::Watching { stats: shown, .. } = &mut screen else {
                panic!()
            };
            *shown = Some(ScreenStats { unseen, ..stats });
            let Screen::Watched(watched) = model(&Display::restore(None, &screen), &screen) else {
                panic!()
            };
            assert_eq!(watched.readout().is_none(), unseen);
        }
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
        first[0].pop_out();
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
            ..Default::default()
        });
        let during = roster(&first, vec![update]);
        assert_eq!(during[0].display.placement, first[0].display.placement);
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
                frames: {
                    let frames = clarity_client::FrameSink::default();
                    frames.put(clarity_client::VideoFrame {
                        width: 2,
                        height: 1,
                        data: vec![255; 8].into(),
                    });
                    frames
                },
            },
        }
    }

    fn status(screen: &RemoteScreen) -> OnAir {
        model(&Display::restore(None, screen), screen).on_air()
    }

    #[test]
    fn roster_reports_sharing_and_pause_regardless_of_subscription() {
        assert_eq!(status(&RemoteScreen::None), OnAir::No);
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
            let expected = if paused { OnAir::Paused } else { OnAir::Live };
            assert_eq!(status(&available), expected);
            assert_eq!(status(&watched), expected);
        }
    }

    #[test]
    fn simultaneous_screens_upload_separate_textures_and_pause_clears_only_one() {
        let mut first = peer("alice");
        let second = peer("bob");
        let mut rows = roster(&[], vec![first.clone(), second.clone()]);
        let ctx = egui::Context::default();
        let mut output = ctx.run_ui(Default::default(), |ui| {
            take_pictures(ui.ctx(), &mut rows);
        });
        output.textures_delta.clear();
        let texture = |row: &Peer| row.display.picture.texture().unwrap().id();
        let second_id = texture(&rows[1]);
        assert_ne!(texture(&rows[0]), second_id);
        let RemoteScreen::Watching { paused, .. } = &mut first.screen else {
            unreachable!()
        };
        *paused = true;
        let refreshed = roster(&rows, vec![first, second]);
        assert!(refreshed[0].display.picture.texture().is_none());
        assert_eq!(texture(&refreshed[1]), second_id);
    }

    #[test]
    fn four_floating_pictures_keep_independent_positions_pins_and_subscriptions() {
        let people = ["alice", "bob", "cara", "dan"].map(peer);
        let mut rows = roster(&[], people.to_vec());
        for person in &people {
            picture_in_picture(&mut rows, &person.sid);
        }
        let window = |peer: &Peer| {
            let Placement::Window(window) = peer.display.placement else {
                panic!()
            };
            window
        };
        assert!(available_corner(&rows).is_none());
        assert!(rows.iter().all(|row| window(row).on_top));
        let corner = window(&rows[0]).corner;
        rows[0].bring_back();
        assert_eq!(available_corner(&rows), corner);
        rows[1].keep_on_top();
        full_screen(&mut rows, "cara");
        assert!(!window(&rows[1]).on_top && window(&rows[2]).on_top);
        assert!(!window(&rows[1]).full && window(&rows[2]).full);
        picture_in_picture(&mut rows, "alice");
        assert_eq!(window(&rows[0]).corner, corner);
        let mut next = people.to_vec();
        if let RemoteScreen::Watching { paused, .. } = &mut next[3].screen {
            *paused = true;
        }
        next[1] = peer("bob");
        next.reverse();
        let reordered = roster(&rows, next);
        assert_eq!(reordered[2].display.placement, Placement::Stage);
        for index in [0, 1, 3] {
            assert_eq!(window(&reordered[index]), window(&rows[3 - index]));
        }
    }

    #[test]
    fn a_window_survives_a_pause_but_not_a_fresh_subscription() {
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
        assert_eq!(rows[0].display.placement, Placement::Stage);
        rows[0].pop_out();
        let window = rows[0].display.placement;
        assert!(matches!(window, Placement::Window(_)));
        let paused = roster(&rows, vec![peer(frames.clone(), true)]);
        assert_eq!(paused[0].display.placement, window);
        let restored = roster(&paused, vec![peer(frames, false)]);
        assert_eq!(restored[0].display.placement, window);
        let replacement = roster(&restored, vec![peer(Default::default(), false)]);
        assert_eq!(replacement[0].display.placement, Placement::Stage);
    }

    #[test]
    fn a_screen_stays_in_its_place_when_another_one_is_chosen() {
        let ctx = egui::Context::default();
        let mut call = Panel::default();
        call.join(("g", "c"), |_| Port::demo());
        let offered = |sid: &str| VoicePeer {
            screen: RemoteScreen::Available {
                sid: format!("video-{sid}"),
                paused: false,
                audio: None,
            },
            ..peer(sid)
        };
        let mut people = ["alice", "bob", "cara"].map(offered);
        let mut choose = |call: &mut Panel, index: usize, watched: bool| {
            let sid = people[index].sid.clone();
            people[index] = if watched { peer(&sid) } else { offered(&sid) };
            call.says(&ctx, vec![VoiceEvent::Roster(people.to_vec())]);
            let model = call.model(&[]).unwrap();
            let shown = model.watched().map(|(who, _)| who.id.clone());
            shown.collect::<Vec<_>>()
        };
        assert_eq!(choose(&mut call, 2, true), ["cara"]);
        assert_eq!(choose(&mut call, 0, true), ["cara", "alice"]);
        call.act(CallAct::PopOut("cara".into()));
        call.act(CallAct::BringBack("cara".into()));
        assert_eq!(choose(&mut call, 1, false), ["cara", "alice"]);
        // Whoever is chosen again comes last.
        assert_eq!(choose(&mut call, 2, false), ["alice"]);
        assert_eq!(choose(&mut call, 1, true), ["alice", "bob"]);
        assert_eq!(choose(&mut call, 0, false), ["bob"]);
        assert_eq!(choose(&mut call, 0, true), ["bob", "alice"]);
    }

    #[test]
    fn only_one_screen_has_the_window_of_the_app_to_itself() {
        let mut rows = roster(&[], vec![peer("alice"), peer("bob"), peer("cara")]);
        rows[2].pop_out();
        let own = rows[2].display.placement;
        let places = |rows: &[Peer]| [0, 1, 2].map(|i| rows[i].display.placement);
        full_screen(&mut rows, "alice");
        assert_eq!(places(&rows), [Placement::Full, Placement::Stage, own]);
        full_screen(&mut rows, "bob");
        assert_eq!(places(&rows), [Placement::Stage, Placement::Full, own]);
        // A window fills a display by itself.
        full_screen(&mut rows, "cara");
        assert_eq!(rows[1].display.placement, Placement::Full);
        assert!(rows[2].display.placement.full());
        full_screen(&mut rows, "nobody");
        full_screen(&mut rows, "bob");
        assert_eq!(rows[1].display.placement, Placement::Stage);
    }

    #[test]
    fn a_page_takes_only_the_pictures_it_shows() {
        let taken =
            |rows: &[Peer]| [0, 1, 2].map(|i: usize| rows[i].display.picture.texture().is_some());
        let mut rows = roster(&[], vec![peer("alice"), peer("bob"), peer("cara")]);
        rows[2].pop_out();
        full_screen(&mut rows, "bob");
        let ctx = egui::Context::default();
        let draw = |rows: &mut Vec<Peer>| {
            let mut output = ctx.run_ui(Default::default(), |ui| take_pictures(ui.ctx(), rows));
            output.textures_delta.clear();
        };
        draw(&mut rows);
        assert_eq!(taken(&rows), [false, true, false]);
        full_screen(&mut rows, "bob");
        draw(&mut rows);
        assert_eq!(taken(&rows), [true, true, false]);
    }

    #[test]
    fn a_screen_keeps_the_shape_of_its_last_picture_while_it_is_paused() {
        let mut shared = peer("alice");
        let mut rows = roster(&[], vec![shared.clone()]);
        assert_eq!(rows[0].display.ratio, 16.0 / 9.0, "a guess");
        let ctx = egui::Context::default();
        let mut output = ctx.run_ui(Default::default(), |ui| rows[0].refresh(ui.ctx()));
        output.textures_delta.clear();
        assert_eq!(rows[0].display.ratio, 2.0);
        let RemoteScreen::Watching { paused, .. } = &mut shared.screen else {
            unreachable!()
        };
        *paused = true;
        let rows = roster(&rows, vec![shared]);
        assert!(rows[0].display.picture.texture().is_none());
        assert_eq!(rows[0].display.ratio, 2.0);
    }
}
