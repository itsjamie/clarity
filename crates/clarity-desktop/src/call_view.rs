//! The page of the call: its header, the stage, the controls below it, and
//! the chat or the members beside it. It draws a [`CallModel`] and answers
//! with a [`CallAct`], so a real call and the demo look the same.
use super::{
    CallAct, CallModel, Loss, OnAir, Phase, PushToTalk, Screen, Share, Speakers, call_screen,
    call_stage::Stage,
};
use crate::{
    groups::{CallEnd, CallSide, EndReason, Groups, Intent, ROOMY},
    icons::{self, Icon},
    names::Names,
    page::{page_header, side_panel},
    placement::Placement,
    screen_tools::Act,
    theme::{CONTROL_RADIUS, Palette, mod_key},
    ui::{
        Button, IconButton, Kind, Tone, banner, close_layer, empty_state, field_label, keyed,
        live_pill, note, notice, paused_pill, plain, popover, row, sheet_open, spinner,
        status_icon, strong, switch_row, text,
    },
    volume::{Sound, VolumeRow},
};
use clarity_protocol::{GroupChannel, GroupSnapshot};
use egui::{
    Align, Align2, Context, FontId, Id, Key, Layout, Rect, Response, Ui, UiBuilder, pos2, vec2,
};

/// Buttons in the bar under the stage, the gap between them, and the bar.
const BUTTON: f32 = 44.0;
const GAP: f32 = 12.0;
const BAR: f32 = 72.0;
/// Both sides of the bar need this much before anything stands there.
const ASIDE: f32 = 150.0;

impl Groups {
    pub(in crate::groups) fn call_page(
        &mut self,
        ui: &mut Ui,
        pal: &Palette,
        names: Names,
        group: &GroupSnapshot,
    ) {
        self.voice.refresh_screens(ui.ctx());
        let Some(call) = self.call().filter(|call| call.group == group.id) else {
            return self.ended_page(ui, pal);
        };
        let chosen = match call.alone() {
            Some((who, screen)) => {
                let (view, area) = ((names.of(&who.code), who, screen), ui.max_rect());
                let act = call_screen::show(ui, pal, area, view, Some(&call));
                tell_over(ui, pal, &notices(&call), area).or(act)
            }
            None => self.call_panes(ui, pal, names, group, &call),
        };
        if let Some(act) = chosen.or_else(|| full_screen_key(ui, &call)) {
            follow(ui.ctx(), &act);
            self.call_act(act);
            ui.ctx().request_repaint();
        }
    }

    fn call_panes(
        &mut self,
        ui: &mut Ui,
        pal: &Palette,
        names: Names,
        group: &GroupSnapshot,
        call: &CallModel,
    ) -> Option<CallAct> {
        let chat = self.places.chat(group);
        let wide = ui.ctx().content_rect().width() >= ROOMY;
        let side = side(self.panels.call, chat.is_some(), wide, on_stage(call));
        let (_, chosen) = page_header(
            ui,
            pal,
            |ui| header(ui, pal, call),
            |ui| {
                if call.on_air == OnAir::Live {
                    let viewers = call.audience.as_ref().map(|ids| {
                        let mut viewers: Vec<_> = ids
                            .iter()
                            .map(|id| {
                                // The media subscription can arrive one roster early.
                                call.people
                                    .iter()
                                    .find(|who| &who.id == id)
                                    .map_or("Joining…", |who| names.of(&who.code))
                            })
                            .collect();
                        viewers.sort_unstable();
                        viewers
                    });
                    let budget = (ui.ctx().content_rect().width() - 840.0).clamp(52.0, 310.0);
                    crate::audience::show(ui, pal, viewers.as_deref(), budget);
                }
                side_buttons(ui, pal, side, chat.is_some())
            },
        );
        if chosen.is_some() {
            self.panels.call = chosen;
        }
        let rest = ui.available_rect_before_wrap();
        let (main, beside) = rest.split_left_right_at_x(rest.right() - width(side, rest.width()));
        let mut act = None;
        if main.width() > 0.0 {
            let itself = UiBuilder::new().id(Id::new("call itself")).max_rect(main);
            act = self.call_itself(&mut ui.new_child(itself), pal, names, group, call);
        }
        if beside.width() > 0.0 {
            self.call_beside(ui, pal, names, group, (side, chat, beside));
        }
        act
    }

    /// The panel starts at the line of the header and goes down to the edge.
    fn call_beside(
        &mut self,
        ui: &mut Ui,
        pal: &Palette,
        names: Names,
        group: &GroupSnapshot,
        (side, chat, rect): (CallSide, Option<&GroupChannel>, Rect),
    ) {
        let mut ui = side_panel(ui, pal, side, rect);
        match (side, chat) {
            (CallSide::Chat, Some(channel)) => self.chat(&mut ui, pal, names, group, channel),
            (CallSide::Members, _) => self.member_list(&mut ui, pal, names, group),
            _ => {}
        }
    }

    /// The stage and the controls below it.
    fn call_itself(
        &mut self,
        ui: &mut Ui,
        pal: &Palette,
        names: Names,
        group: &GroupSnapshot,
        call: &CallModel,
    ) -> Option<CallAct> {
        let area = ui.max_rect();
        if on_stage(call) {
            // Around a picture everything goes dark.
            ui.painter().rect_filled(area, 0, pal.stage);
        }
        let (above, bar) = area.split_top_bottom_at_y(area.bottom() - BAR);
        let aside = (area.width() - 5.0 * BUTTON - 4.0 * GAP) / 2.0 - 28.0;
        let mut act = None;
        let mut stage_area = above;
        let news = notices(call);
        if !news.is_empty() {
            let id = Id::new("call notices");
            let top = UiBuilder::new().id(id).max_rect(above.shrink(GAP));
            let mut ui = ui.new_child(top);
            act = tell(&mut ui, pal, &news, None);
            stage_area.min.y = ui.min_rect().bottom();
        }
        let bar_has_room = aside >= ASIDE;
        if !bar_has_room && call.talk != PushToTalk::Off {
            // No room for it beside the buttons.
            let foot = stage_area.with_min_y(stage_area.bottom() - 20.0);
            stage_area.max.y = foot.top();
            talk_state(ui, pal, call, foot, Align::Center);
        }
        let me = self.me.clone();
        let stage = Stage {
            pal,
            names,
            me: &me,
            call,
        };
        let mut card = |ui: &mut Ui, trigger: &Response, code: &str| {
            self.person_card(ui, pal, trigger, names, group, code);
        };
        let mut in_bar = false;
        if call.phase == Phase::Joining {
            let mut ui = ui.new_child(UiBuilder::new().max_rect(stage_area));
            let title = format!("Joining {}…", call.channel_name);
            empty_state(
                &mut ui,
                pal,
                Icon::Speaker,
                &title,
                "You start muted.",
                |ui| spinner(ui, pal, 20.0),
            );
        } else {
            let plan = stage.plan(stage_area, bar_has_room);
            act = stage.show(ui, &plan, &mut card).or(act);
            in_bar = !plan.has_tiles() && bar_has_room;
        }
        if in_bar {
            let left = Rect::from_min_size(bar.min + vec2(16.0, 0.0), vec2(aside, BAR));
            act = stage.crowd(ui, left, &mut card).or(act);
        }
        // Whatever is above them, these stay the same ones: a menu that is
        // open, or the focus, must not go when somebody shares a screen.
        let chosen = keyed(ui, "call controls", |ui| {
            row(ui, bar, Align::Center, |ui| {
                ui.spacing_mut().item_spacing.x = GAP;
                call_buttons(ui, pal, call, BUTTON, |ui| {
                    let audio = IconButton::new(Icon::Settings, "Audio settings")
                        .size(BUTTON)
                        .kind(Kind::Neutral)
                        .show(ui, pal);
                    popover(ui, pal, &audio, 320.0, |ui| self.call_audio(ui, pal, call)).flatten()
                })
            })
            .0
        });
        if bar_has_room && call.talk != PushToTalk::Off {
            let right = Rect::from_min_max(pos2(bar.right() - 16.0 - aside, bar.top()), bar.max)
                .with_max_x(bar.right() - 16.0);
            talk_state(ui, pal, call, right, Align::Max);
        }
        chosen.or(act)
    }

    /// What can change during a call.
    fn call_audio(&mut self, ui: &mut Ui, pal: &Palette, call: &CallModel) -> Option<CallAct> {
        let mut act = None;
        ui.spacing_mut().item_spacing.y = 12.0;
        let before = self.voice.audio();
        let mut audio = before.clone();
        self.setup.pickers(ui, pal, &mut audio);
        let choice = &mut audio.push_to_talk;
        call.talk.switches(choice, |title, about, on| {
            switch_row(ui, pal, on, title, about).then_some(!on)
        });
        if audio != before {
            self.intents.push(Intent::UseAudio(audio));
        }
        let settings = Button::neutral("All audio settings").full_width();
        if settings.show(ui, pal).clicked() {
            act = Some(CallAct::AudioSettings);
            close_layer(ui);
        }
        if let Some((server, route)) = self.voice.routing() {
            use clarity_client::voice::VoiceRouting;
            if route != VoiceRouting::Legacy
                && switch_row(
                    ui,
                    pal,
                    server,
                    "Use the server for this call",
                    "Forward microphones and watched screens through your server.",
                )
            {
                act = Some(CallAct::Server(!server));
            }
            let description = match route {
                VoiceRouting::Idle => "No media is being sent yet.",
                VoiceRouting::Peer => "Media is peer to peer.",
                VoiceRouting::Server { capacity: true } => {
                    "The server is forwarding media to reduce upload."
                }
                VoiceRouting::Server { capacity: false } => "Media goes through the server.",
                VoiceRouting::Mixed { capacity: true } => {
                    "Some media goes through the server to reduce upload."
                }
                VoiceRouting::Mixed { capacity: false } => {
                    "Some media goes peer to peer and some through the server."
                }
                VoiceRouting::OlderParticipant => {
                    "An older app needs forwarding. Turn it on to include that person."
                }
                VoiceRouting::Legacy => "This server only supports forwarded calls.",
            };
            note(ui, pal, Tone::Info, description);
        }
        act
    }

    /// What you can do about somebody who is in your call. Nothing for people
    /// who are not in it. It stands in their card.
    pub(in crate::groups) fn call_controls(
        &mut self,
        ui: &mut Ui,
        pal: &Palette,
        name: &str,
        code: &str,
    ) {
        let Some(call) = self.call() else { return };
        let Some(who) = call.people.iter().find(|who| who.code == code) else {
            return;
        };
        let id = || who.id.clone();
        field_label(ui, pal, "Voice volume");
        let label = format!("Volume for {name}");
        let room = ui.available_width();
        let mut act = match VolumeRow::voice(&label, who.volume).show(ui, pal, room) {
            Some(Sound::Mute) => Some(CallAct::MutePerson(id())),
            Some(Sound::Level(percent, dragging)) => Some(CallAct::Volume {
                id: id(),
                percent,
                dragging,
            }),
            None => None,
        };
        match &who.screen {
            Screen::None => {}
            Screen::Offered { .. } => {
                let watch = Button::neutral("Watch screen")
                    .icon(Icon::Monitor)
                    .full_width()
                    .enabled(call.may_watch());
                if watch.show(ui, pal).clicked() {
                    self.call_act(CallAct::Watch(id()));
                    follow(ui.ctx(), &CallAct::Watch(id()));
                    self.open_call();
                    close_layer(ui);
                }
            }
            Screen::Watched(screen) => {
                if let Some(volume) = screen.sound {
                    field_label(ui, pal, "Screen volume");
                    let label = call_screen::tools(name, screen).volume_label();
                    let sound = VolumeRow::screen(&label, volume).show(ui, pal, room);
                    let does = |sound| call_screen::does(who, screen, Act::Sound(sound));
                    act = sound.map(does).or(act);
                }
                let stop = Button::neutral("Stop watching")
                    .icon(Icon::Close)
                    .full_width();
                if stop.show(ui, pal).clicked() {
                    act = Some(CallAct::StopWatching(id()));
                    close_layer(ui);
                }
            }
        }
        if let Some(act) = act {
            self.call_act(act);
        }
    }

    /// A call that ended without the user leaving it.
    fn ended_page(&mut self, ui: &mut Ui, pal: &Palette) {
        let Some(CallEnd { reason, again }) = self.call_end() else {
            return;
        };
        let (title, body) = reason.explain();
        let (mut join, mut audio, mut close) = (false, false, false);
        let icon = match reason {
            EndReason::NoAudio => Icon::SpeakerOff,
            EndReason::Call(_) => Icon::LeaveCall,
        };
        empty_state(ui, pal, icon, title, body, |ui| {
            if again.is_some() {
                join = Button::primary(reason.retry()).show(ui, pal).clicked();
            }
            if reason == EndReason::NoAudio {
                audio = Button::neutral("Audio settings").show(ui, pal).clicked();
            }
            close = Button::neutral("Close").show(ui, pal).clicked();
        });
        if let Some((group, channel)) = again.filter(|_| join) {
            self.intents.push(Intent::JoinCall { group, channel });
        }
        if audio {
            self.call_act(CallAct::AudioSettings);
        }
        if close {
            self.call_act(CallAct::Leave);
        }
    }
}

/// What stands beside the call now. Until somebody chooses, the chat does in a
/// wide window, but it never takes room from a screen that is watched.
fn side(chosen: Option<CallSide>, chat: bool, wide: bool, picture: bool) -> CallSide {
    match chosen {
        Some(CallSide::Chat) if !chat => CallSide::Nothing,
        Some(side) => side,
        None if chat && wide && !picture => CallSide::Chat,
        None => CallSide::Nothing,
    }
}

/// There is a watched screen among the people.
fn on_stage(call: &CallModel) -> bool {
    let mut watched = call.watched();
    watched.any(|(_, screen)| screen.placement == Placement::Stage)
}

/// The controls of the call keep their room beside a panel. One that would be too narrow to read
/// has the whole page until it is closed. The sidebar still has the controls.
fn width(side: CallSide, pane: f32) -> f32 {
    let (wanted, least): (f32, f32) = match side {
        CallSide::Nothing => return 0.0,
        CallSide::Chat => (340.0, 260.0),
        CallSide::Members => (240.0, 200.0),
    };
    let room = pane - 300.0;
    if room < least {
        pane
    } else {
        wanted.min(room).floor()
    }
}

/// Shows one of the panels, or none when it is the one that is open.
fn side_buttons(ui: &mut Ui, pal: &Palette, side: CallSide, chat: bool) -> Option<CallSide> {
    let mut chosen = None;
    let all = [
        (CallSide::Chat, Icon::Chat, "Chat"),
        (CallSide::Members, Icon::People, "Members"),
    ];
    for (panel, icon, label) in all {
        if panel == CallSide::Chat && !chat {
            continue;
        }
        let open = side == panel;
        let button = IconButton::new(icon, label).pressed(open);
        if button.show(ui, pal).clicked() {
            chosen = Some(if open { CallSide::Nothing } else { panel });
        }
    }
    chosen
}

/// The channel, its group, and how the call is. A long name makes way for what
/// comes after it.
fn header(ui: &mut Ui, pal: &Palette, call: &CallModel) {
    icons::show(ui, Icon::Speaker, 18.0, pal.text_muted);
    let reduced = call.watched().find_map(|(_, screen)| screen.reduced);
    let state = match call.phase.connected() {
        true => text(format!("{} here", call.count()), 12.5, pal.text_muted),
        false => strong(call.phase.label(), 12.5, call.phase.color(pal)),
    };
    let after = ui.painter().layout_no_wrap(
        state.text().to_owned(),
        FontId::proportional(12.5),
        pal.text,
    );
    let gap = ui.spacing().item_spacing.x;
    let after = after.size().x + 4.0 + gap + if reduced.is_some() { 16.0 + gap } else { 0.0 };
    let name = strong(&call.channel_name, 15.0, pal.text_bright);
    let room = ui.available_width() - after;
    ui.scope(|ui| {
        ui.set_max_width(room);
        ui.add(plain(name).truncate());
    });
    let room = ui.available_width() - after;
    if room > 60.0 {
        ui.scope(|ui| {
            ui.set_max_width(room);
            ui.add(plain(text(&call.group_name, 12.5, pal.text_muted)).truncate());
        });
    }
    ui.add(plain(state));
    if let Some(why) = reduced {
        status_icon(ui, pal, Icon::Signal, why, pal.amber);
    }
}

impl CallModel {
    /// How the call is, where there is no room for a sentence. The page says
    /// more about all of it.
    pub fn state(&self, pal: &Palette) -> (&'static str, egui::Color32) {
        if self.speakers.silent() && self.phase.connected() {
            return ("No sound", pal.amber);
        }
        let share = match self.share {
            _ if self.kept => Some("Sharing didn't change"),
            Share::Failed => Some("Sharing failed"),
            Share::Gone(_) => Some("Sharing ended"),
            _ => None,
        };
        match (self.phase.label(), share) {
            (Phase::CONNECTED, Some(words)) => (words, pal.amber),
            (words, _) => (words, self.phase.color(pal)),
        }
    }
}

impl Phase {
    /// The color of [`Phase::label`].
    pub fn color(self, pal: &Palette) -> egui::Color32 {
        match self {
            Self::Joining => pal.text_muted,
            Self::Reconnecting | Self::Interrupted | Self::Returned | Self::MicFailed => pal.amber,
            _ => pal.green,
        }
    }
}

/// Something the user should know about the call.
pub struct Notice {
    tone: Tone,
    sentence: &'static str,
    /// What to do about it, and what takes it away once it was read. None
    /// while there is nothing to do.
    answer: Option<(&'static str, CallAct, CallAct)>,
}

/// Why you hear nobody, or nobody hears you.
pub fn about_sound(call: &CallModel) -> Vec<Notice> {
    let all = [about_speakers(call.speakers), about_microphone(call)];
    all.into_iter().flatten().collect()
}

/// The most important first.
fn notices(call: &CallModel) -> Vec<Notice> {
    let mut all = about_sound(call);
    all.extend(about_share(call));
    all
}

/// Draws them below each other, on `ground` where they could not be read
/// without, and returns the answer to one of them.
fn tell(
    ui: &mut Ui,
    pal: &Palette,
    notices: &[Notice],
    ground: Option<egui::Color32>,
) -> Option<CallAct> {
    let mut act = None;
    ui.spacing_mut().item_spacing.y = 8.0;
    for Notice {
        tone,
        sentence,
        answer,
    } in notices
    {
        let (top, below) = (ui.cursor().top(), ui.painter().add(egui::Shape::Noop));
        match answer {
            None => drop(banner(ui, pal, *tone, sentence, None)),
            Some((label, does, read)) => {
                let (button, dismissed) = notice(ui, pal, *tone, sentence, label);
                if button.clicked() {
                    act = Some(does.clone());
                } else if dismissed {
                    act = Some(read.clone());
                }
            }
        }
        if let Some(ground) = ground {
            let rect = ui.min_rect().with_min_y(top);
            ui.painter().set(
                below,
                egui::Shape::rect_filled(rect, CONTROL_RADIUS, ground),
            );
        }
    }
    act
}

/// The same over a picture that hides the rest of the call. They lie at its top,
/// because its controls are at the bottom.
pub(super) fn tell_over(
    ui: &mut Ui,
    pal: &Palette,
    notices: &[Notice],
    picture: Rect,
) -> Option<CallAct> {
    let size = vec2(600.0_f32.min(picture.width() - 2.0 * GAP), picture.height());
    let area = Align2::CENTER_TOP.align_size_within_rect(size, picture.translate(vec2(0.0, GAP)));
    let id = Id::new("notices over a picture");
    let mut ui = ui.new_child(UiBuilder::new().id(id).max_rect(area));
    tell(&mut ui, pal, notices, Some(pal.panel))
}

fn about_speakers(speakers: Speakers) -> Option<Notice> {
    (speakers == Speakers::Gone).then_some(Notice {
        tone: Tone::Warning,
        sentence: "Your speakers aren't working, so you can't hear anyone.",
        answer: Some((
            "Choose speakers",
            CallAct::AudioSettings,
            CallAct::DismissSpeakers,
        )),
    })
}

fn about_microphone(call: &CallModel) -> Option<Notice> {
    let answer = |label| call.mic().map(|act| (label, act, CallAct::Mute));
    let (tone, sentence, answer) = match call.phase {
        Phase::MicFailed => (
            Tone::Warning,
            match call.speakers.silent() {
                true => "Your microphone isn't working.",
                false => "Your microphone isn't working. You can still listen.",
            },
            // A key press tries again too, but the user may want to read on.
            answer("Try again").or(Some((
                "Choose microphone",
                CallAct::AudioSettings,
                CallAct::Mute,
            ))),
        ),
        Phase::Returned => (Tone::Info, "You're back, and muted.", answer("Unmute")),
        Phase::Interrupted => (
            Tone::Warning,
            "Nobody can hear you until the connection is back.",
            None,
        ),
        _ => return None,
    };
    Some(Notice {
        tone,
        sentence,
        answer,
    })
}

fn about_share(call: &CallModel) -> Option<Notice> {
    let (tone, sentence, label, act) = match call.share {
        _ if call.kept => (
            Tone::Error,
            "That couldn't be shared, so nothing changed. Pick something else.",
            "Change source",
            CallAct::ChangeShare,
        ),
        Share::Failed => (
            Tone::Error,
            "Your screen couldn't be shared. Try again or pick another.",
            "Share screen",
            CallAct::ShareScreen,
        ),
        Share::Gone(loss) => (
            Tone::Info,
            match loss {
                Loss::Source => "What you shared was closed, so sharing ended.",
                Loss::Connection => "The connection was lost, so sharing ended.",
            },
            "Share screen",
            CallAct::ShareScreen,
        ),
        _ => return None,
    };
    let answer = (label, act, CallAct::DismissShare);
    Some(Notice {
        tone,
        sentence,
        answer: call.phase.connected().then_some(answer),
    })
}

/// Whether the key opens the microphone now, or how to do that.
fn talk_state(ui: &mut Ui, pal: &Palette, call: &CallModel, rect: Rect, align: Align) {
    let (words, color) = match way_to_talk(call) {
        Some(way) if !call.phase.mic_on() => (way, pal.text_muted),
        _ => (HEARD.to_owned(), pal.green),
    };
    let layout = Layout::left_to_right(Align::Center).with_main_align(align);
    let mut ui = ui.new_child(UiBuilder::new().max_rect(rect).layout(layout));
    ui.add(plain(text(words, 12.5, color)).wrap().halign(align));
}

const HEARD: &str = "You can be heard";

/// What to do before anybody hears you. None when that is a click on the
/// microphone.
fn way_to_talk(call: &CallModel) -> Option<String> {
    match call.phase {
        Phase::Deafening | Phase::Deafened => Some("Undeafen to talk".to_owned()),
        _ => (call.talk != PushToTalk::Off).then(|| call.talk.hint()),
    }
}

/// Mute, deafen, share, whatever `more` adds, and leave. The same buttons
/// everywhere, so they can never say different things.
pub fn call_buttons(
    ui: &mut Ui,
    pal: &Palette,
    call: &CallModel,
    size: f32,
    more: impl FnOnce(&mut Ui) -> Option<CallAct>,
) -> Option<CallAct> {
    let mut act = mic_button(ui, pal, call, size, at_rest(size));
    let deafen = call.deafen();
    let deaf = call.phase.deafened();
    let changing = matches!(call.phase, Phase::Deafening | Phase::Restoring);
    let (icon, label) = if deaf {
        (Icon::HeadphonesOff, "Undeafen")
    } else {
        (Icon::Headphones, "Deafen")
    };
    let button = IconButton::new(icon, label)
        .kind(at_rest(size))
        .busy(changing)
        .enabled(deafen.is_some() || changing)
        .shortcut(deafen_keys());
    let button = if deaf { red(button, pal, size) } else { button };
    if button.size(size).show(ui, pal).clicked() {
        act = deafen;
    }

    let button = match call.share {
        share if share.on() => {
            let stop = IconButton::new(Icon::StopShare, "Stop sharing").kind(at_rest(size));
            red(stop, pal, size).busy(share == Share::Stopping)
        }
        _ => IconButton::new(Icon::ShareScreen, "Share screen")
            .kind(at_rest(size))
            .enabled(call.may_share()),
    };
    if button.size(size).show(ui, pal).clicked() {
        act = Some(if call.may_share() {
            CallAct::ShareScreen
        } else {
            CallAct::StopShare
        });
    }

    act = more(ui).or(act);
    let leave = IconButton::new(Icon::LeaveCall, "Leave call").kind(Kind::Danger);
    if leave.size(size).show(ui, pal).clicked() {
        act = Some(CallAct::Leave);
    }
    act
}

/// Icons alone in small places, filled squares under the stage.
fn at_rest(size: f32) -> Kind {
    if size < BUTTON {
        Kind::Ghost
    } else {
        Kind::Neutral
    }
}

/// Something that is off, or that ends with a click. In the mini panel only
/// Leave has a red fill: a call starts muted, and that is no alarm.
fn red<'a>(button: IconButton<'a>, pal: &Palette, size: f32) -> IconButton<'a> {
    match size < BUTTON {
        true => button.color(pal.red),
        false => button.kind(Kind::Danger),
    }
}

/// Opens and closes your microphone, and says how it is.
pub(super) fn mic_button(
    ui: &mut Ui,
    pal: &Palette,
    call: &CallModel,
    size: f32,
    at_rest: Kind,
) -> Option<CallAct> {
    let mic = call.mic();
    let muted = !matches!(call.phase, Phase::Opening | Phase::Live | Phase::Muting);
    let way = way_to_talk(call);
    let (icon, label) = match (call.phase, &way) {
        (Phase::MicFailed, None) => (Icon::MicOff, "Try the microphone again"),
        (_, Some(way)) if muted => (Icon::MicOff, way.as_str()),
        (_, Some(_)) => (Icon::Mic, HEARD),
        _ if muted => (Icon::MicOff, "Unmute"),
        _ => (Icon::Mic, "Mute"),
    };
    let button = IconButton::new(icon, label)
        .size(size)
        .kind(at_rest)
        .busy(call.phase == Phase::Muting)
        .enabled(mic.is_some() || call.phase == Phase::Muting);
    let button = if muted {
        red(button, pal, size)
    } else {
        button
    };
    let button = match way {
        Some(_) => button,
        None => button.shortcut(mute_keys()),
    };
    // The microphone is not open yet.
    let button = match call.phase {
        Phase::Opening => button.color(pal.amber),
        _ => button,
    };
    button.show(ui, pal).clicked().then_some(mic).flatten()
}

fn mute_keys() -> &'static str {
    match mod_key() {
        "⌘" => "⌘+Shift+M",
        _ => "Ctrl+Shift+M",
    }
}

fn deafen_keys() -> &'static str {
    match mod_key() {
        "⌘" => "⌘+Shift+D",
        _ => "Ctrl+Shift+D",
    }
}

/// F11 on the page: the screen with the focus, else the one under the pointer,
/// else the first.
fn full_screen_key(ui: &Ui, call: &CallModel) -> Option<CallAct> {
    let ctx = ui.ctx();
    if sheet_open(ctx) || !ui.input(|input| input.key_pressed(Key::F11)) {
        return None;
    }
    let here: Vec<_> = call
        .watched()
        .filter(|(_, screen)| !matches!(screen.placement, Placement::Window(_)))
        .map(|(who, _)| (who, ctx.read_response(call_screen::id(&who.id))))
        .collect();
    let find = |wanted: fn(&Response) -> bool| {
        let mut all = here.iter();
        all.find(|(_, picture)| picture.as_ref().is_some_and(wanted))
    };
    find(Response::has_focus)
        .or_else(|| find(Response::contains_pointer))
        .or(here.first())
        .map(|(who, _)| CallAct::FullScreen(who.id.clone()))
}

/// Marks a screen that others can see, the same way everywhere.
pub(in crate::groups) fn share_pill(ui: &mut Ui, pal: &Palette, on_air: OnAir) {
    match on_air {
        OnAir::No => {}
        OnAir::Live => {
            live_pill(ui, pal);
        }
        OnAir::Paused => {
            paused_pill(ui, pal);
        }
    }
}

/// Which of the two places of somebody.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Spot {
    /// Their screen on the stage.
    Screen,
    /// Their tile, or their place in the bar.
    Person,
}

/// Where the focus goes when a button moved a screen and is gone itself. It
/// waits until that place is drawn, but not for long.
#[derive(Clone)]
struct NextFocus {
    who: String,
    spot: Spot,
    /// What had it. Whoever has moved on meanwhile stays where they are.
    from: Option<Id>,
    until: f64,
}

const NEXT_FOCUS: &str = "call next focus";

/// Lets the focus follow the screen that `act` moves.
pub(in crate::groups) fn follow(ctx: &Context, act: &CallAct) {
    let (who, spot) = match act {
        CallAct::Watch(who) | CallAct::BringBack(who) | CallAct::FullScreen(who) => {
            (who, Spot::Screen)
        }
        CallAct::PopOut(who) | CallAct::PictureInPicture(who) | CallAct::StopWatching(who) => {
            (who, Spot::Person)
        }
        _ => return,
    };
    let next = NextFocus {
        who: who.clone(),
        spot,
        from: ctx.memory(|memory| memory.focused()),
        until: ctx.input(|input| input.time) + 1.0,
    };
    ctx.data_mut(|data| data.insert_temp(Id::new(NEXT_FOCUS), next));
}

/// Gives `response`, which stands for that place, the focus if it is next.
pub(super) fn takes_focus(ui: &Ui, who: &str, spot: Spot, response: &Response) {
    let key = Id::new(NEXT_FOCUS);
    let Some(next) = ui.data(|data| data.get_temp::<NextFocus>(key)) else {
        return;
    };
    if next.who != who || next.spot != spot {
        return;
    }
    ui.data_mut(|data| data.remove::<NextFocus>(key));
    let focused = ui.memory(|memory| memory.focused());
    let in_time = ui.input(|input| input.time) <= next.until;
    if in_time && (focused.is_none() || focused == next.from) {
        response.request_focus();
    }
}

#[cfg(test)]
mod tests {
    use super::super::model::testing::{call, person, watched};
    use super::*;

    #[test]
    fn the_chat_stands_beside_a_call_until_a_screen_needs_the_room() {
        use CallSide::{Chat, Members, Nothing};
        // What was chosen, a chat to show, a wide window, a watched screen.
        for (chosen, chat, wide, picture, shown) in [
            (None, true, true, false, Chat),
            (None, true, true, true, Nothing),
            (None, true, false, false, Nothing),
            (None, false, true, false, Nothing),
            // Whoever chose something keeps it.
            (Some(Chat), true, false, true, Chat),
            (Some(Nothing), true, true, false, Nothing),
            (Some(Members), false, false, true, Members),
            // This group has no text channel.
            (Some(Chat), false, true, false, Nothing),
        ] {
            assert_eq!(side(chosen, chat, wide, picture), shown);
        }
    }

    #[test]
    fn a_panel_leaves_the_controls_of_the_call_their_room() {
        for panel in [CallSide::Chat, CallSide::Members] {
            for pane in [560.0, 636.0, 1056.0, 1616.0] {
                assert!(pane - width(panel, pane) >= 5.0 * BUTTON + 4.0 * GAP);
                assert!(width(panel, pane) >= 240.0, "wide enough to read");
            }
            // There is no room for both.
            assert_eq!(width(panel, 323.0), 323.0);
        }
        assert_eq!(width(CallSide::Nothing, 1056.0), 0.0);
    }

    #[test]
    fn only_a_screen_among_the_people_makes_the_stage_dark() {
        let watching = |placement| {
            let screen = Screen::Watched(watched(placement));
            on_stage(&call(vec![person("dan", screen)]))
        };
        assert!(watching(Placement::Stage));
        assert!(!watching(Placement::own_window()));
        assert!(!on_stage(&call(vec![person("dan", Screen::None)])));
    }

    #[test]
    fn every_notice_can_be_read_away_or_ends_by_itself() {
        for phase in [Phase::MicFailed, Phase::Returned] {
            let mut call = call(vec![]);
            call.phase = phase;
            let notice = about_microphone(&call).expect("something to say");
            let (_, does, read) = notice.answer.expect("something to do");
            assert_eq!((does, read), (CallAct::Unmute, CallAct::Mute));
        }
        let mut call = call(vec![]);
        call.phase = Phase::Interrupted;
        let notice = about_microphone(&call).expect("nobody hears them");
        assert!(notice.answer.is_none(), "it waits for the connection");
        let ended = [Loss::Source, Loss::Connection].map(Share::Gone);
        for share in [Share::Failed].into_iter().chain(ended) {
            (call.phase, call.share) = (Phase::Reconnecting, share);
            let notice = about_share(&call).expect("something to say");
            assert!(notice.answer.is_none(), "nothing can be shared now");
            call.phase = Phase::Muted;
            let notice = about_share(&call).expect("something to say");
            let (_, does, read) = notice.answer.expect("something to do");
            assert_eq!((does, read), (CallAct::ShareScreen, CallAct::DismissShare));
        }
        // The one before is still on, so this is about another one.
        (call.share, call.kept) = (Share::Live, true);
        let (_, does, _) = about_share(&call).and_then(|it| it.answer).expect("told");
        assert_eq!(does, CallAct::ChangeShare);
        call.kept = false;
        assert!(about_share(&call).is_none());
    }
}
