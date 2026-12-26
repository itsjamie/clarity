//! Recording a voice message in the whole app, with the tone of the test microphone. It is about when
//! that microphone closes.
use super::*;
use std::time::Duration;

const RECORD: &str = "Record a voice message";
const PLAY: &str = "Play voice message";
const BOX: &str = "Message #general";

impl Bench<Window> {
    /// Lets real time pass until this is true, because the recorder has threads of its own.
    #[track_caller]
    fn until(&mut self, what: impl Fn(&mut Self) -> bool) {
        let end = Instant::now() + Duration::from_secs(20);
        while !what(self) {
            assert!(Instant::now() < end, "{:?}", self.names());
            std::thread::sleep(Duration::from_millis(10));
            self.step(vec![]);
        }
    }

    /// Whether something was recorded so far that is worth sending.
    fn has_recorded(&mut self) -> bool {
        self.has("Recording, 0:01")
    }

    fn records(&mut self) -> bool {
        self.groups().records_voice()
    }
}

/// #general, on a server that takes voice messages. The recorder runs.
fn recording(scene: &str) -> Bench<Window> {
    let mut bench = window(NORMAL);
    bench.scene(scene);
    record(&mut bench);
    bench
}

fn record(bench: &mut Bench<Window>) {
    let mut roster = bench.groups().roster().to_vec();
    let size = 50 << 20;
    roster[0].media = Some(clarity_protocol::MediaLimits { size });
    bench.groups().push_roster(roster);
    bench.settle();
    bench.until(|bench| bench.has("Attach or record"));
    bench.click("Attach or record");
    bench.settle();
    bench.click(RECORD);
    bench.settle();
    assert!(bench.records());
}

#[test]
fn a_recorder_takes_the_place_of_the_message_box_until_somebody_ends_it() {
    let mut bench = recording("groups.general");
    assert!(!bench.has(BOX) && !bench.has("Attach or record"));
    assert_eq!(bench.focused(), "Send");
    // The Enter that chose the entry of the menu does not send an empty message.
    bench.key(Key::Enter);
    bench.until(Bench::has_recorded);
    bench.click("Stop");
    bench.until(|bench| bench.has(PLAY));
    assert!(!bench.records());
    assert_eq!(bench.focused(), "Send");
    // Esc throws it away, and the message box is back with what was written there.
    bench.key(Key::Escape);
    bench.settle();
    assert!(!bench.has(PLAY));
    assert_eq!(bench.focused(), BOX);
}

#[test]
fn escape_closes_the_microphone_and_keeps_nothing() {
    let mut bench = recording("groups.general");
    bench.until(Bench::has_recorded);
    bench.key(Key::Escape);
    bench.settle();
    assert!(!bench.records() && !bench.has(PLAY));
    assert_eq!(bench.focused(), BOX);
}

#[test]
fn enter_sends_while_it_records() {
    let mut bench = recording("groups.general");
    bench.write("this waits");
    bench.until(Bench::has_recorded);
    bench.key(Key::Enter);
    // There is no server.
    bench.until(|bench| bench.has("Voice message (0:01) wasn't sent"));
    assert!(!bench.records());
    assert_eq!(bench.focused(), BOX);
}

#[test]
fn enter_sends_after_somebody_listened() {
    let mut bench = recording("groups.general");
    bench.until(Bench::has_recorded);
    bench.click("Stop");
    bench.until(|bench| bench.has(PLAY));
    bench.click(PLAY);
    bench.settle();
    assert_eq!(bench.focused(), "");
    bench.key(Key::Enter);
    bench.until(|bench| bench.has("Voice message (0:01) wasn't sent"));
}

#[test]
fn a_recording_ends_with_its_page_and_waits_there() {
    let mut bench = recording("groups.general");
    bench.until(Bench::has_recorded);
    bench.click_in(Part::Sidebar, "trail-maps");
    bench.until(|bench| !bench.records());
    assert!(bench.has("Message #trail-maps") && !bench.has(PLAY));
    bench.click_in(Part::Sidebar, "general");
    bench.until(|bench| bench.has(PLAY));
    bench.key(Key::Escape);
    bench.settle();
    // A page without a conversation ends it as well.
    bench.click("Attach or record");
    bench.settle();
    bench.click(RECORD);
    bench.until(Bench::has_recorded);
    bench.click_in(Part::Rail, HOME);
    bench.until(|bench| !bench.records());
}

#[test]
fn a_recording_ends_behind_a_dialog() {
    let mut bench = recording("groups.general");
    bench.until(Bench::has_recorded);
    bench.keys(Modifiers::COMMAND, Key::K);
    bench.until(|bench| !bench.records());
    bench.key(Key::Escape);
    bench.settle();
    assert!(bench.has(PLAY));
}

#[test]
fn a_recording_ends_when_the_window_closes() {
    let mut bench = recording("groups.general");
    bench.until(Bench::has_recorded);
    bench.close();
    bench.until(|bench| !bench.records());
    // It is still here for somebody who stays.
    assert!(bench.has(PLAY));
}

#[test]
fn nobody_in_the_call_hears_what_is_recorded() {
    let mut bench = recording("groups.call-away");
    let ctx = bench.ctx.clone();
    let muted = |bench: &mut Bench<Window>| {
        let sent = bench.groups().call_sent();
        sent.iter()
            .any(|command| matches!(command, VoiceCommand::Mute))
    };
    bench.groups().call_sent();
    assert!(
        bench
            .names()
            .iter()
            .any(|name| name.starts_with("You're muted in the call"))
    );
    // Whatever opens the microphone of the call meanwhile, it closes at once.
    bench.click("Unmute");
    bench.settle();
    assert!(muted(&mut bench));
    bench.groups().call_says(&ctx, vec![VoiceEvent::Muted]);
    bench.until(Bench::has_recorded);
    bench.key(Key::Escape);
    bench.settle();
    // It stays muted afterwards.
    assert!(bench.has("Unmute") && !muted(&mut bench));
    assert!(
        !bench
            .names()
            .iter()
            .any(|name| name.starts_with("You're muted in the call"))
    );
}

/// A voice message of a second waits to be sent, and this text behind it.
fn recorded(text: &str) -> Bench<Window> {
    let mut bench = window(NORMAL);
    bench.scene("groups.general");
    bench.write(text);
    bench.settle();
    record(&mut bench);
    bench.until(Bench::has_recorded);
    bench.click("Stop");
    bench.until(|bench| bench.has(PLAY));
    // Stop was pressed once, some time ago.
    bench.wait(1.0);
    bench
}

#[test]
fn escape_closes_a_search_or_an_edit_and_leaves_the_voice_message() {
    let mut bench = recorded("");
    bench.keys(Modifiers::COMMAND, Key::F);
    bench.settle();
    assert_eq!(bench.focused(), "Search messages");
    bench.write("secret");
    bench.key(Key::Escape);
    bench.settle();
    assert!(bench.has(PLAY));
    assert_ne!(bench.focused(), "Search messages");
    assert!(bench.has("Search messages"), "only the button is left");
    // From a message, or from anything else beside the recorder, Esc leads back to it.
    bench.focus("Members");
    bench.settle();
    bench.key(Key::Escape);
    bench.settle();
    assert!(bench.has(PLAY));
    assert_eq!(bench.focused(), "Send");
    bench.key(Key::Escape);
    bench.settle();
    assert!(!bench.has(PLAY));
}

#[test]
fn escape_closes_an_edit_before_it_ends_a_recording() {
    let mut bench = recording("groups.chat-edit");
    assert!(bench.has("Save"));
    bench.key(Key::Escape);
    bench.settle();
    assert!(bench.records() && !bench.has("Save"));
    bench.key(Key::Escape);
    bench.settle();
    assert!(!bench.records());
}

#[test]
fn a_second_press_on_the_recorder_does_not_reach_the_text_that_waited() {
    let unsent = |bench: &mut Bench<Window>| {
        bench.settle();
        bench.get(BOX).value.clone().unwrap_or_default()
    };
    for control in ["Send", "Cancel"] {
        for keys in [false, true] {
            let mut bench = recorded("this waits");
            let at = bench.get(control).rect.center();
            bench.focus(control);
            for _ in 0..2 {
                match keys {
                    true => bench.key(Key::Enter),
                    false => bench.click_at(at),
                }
                bench.wait(0.15);
            }
            assert_eq!(unsent(&mut bench), "this waits", "{control}, {keys}");
        }
    }
    // While it records, the message box comes back a little later.
    let mut bench = window(NORMAL);
    bench.scene("groups.general");
    bench.write("this waits");
    record(&mut bench);
    bench.until(Bench::has_recorded);
    bench.key(Key::Enter);
    bench.until(|bench| bench.has(BOX));
    bench.key(Key::Enter);
    assert_eq!(unsent(&mut bench), "this waits");
}

#[test]
fn a_second_press_on_stop_does_not_send() {
    let mut bench = window(NORMAL);
    bench.scene("groups.general");
    record(&mut bench);
    bench.until(Bench::has_recorded);
    bench.focus("Stop");
    bench.key(Key::Enter);
    bench.until(|bench| bench.has(PLAY));
    bench.key(Key::Enter);
    bench.settle();
    assert!(bench.has(PLAY));
}

#[test]
fn quitting_asks_before_a_voice_message_is_lost() {
    for records in [false, true] {
        for (from, quit) in QUITS {
            let mut bench = window(NORMAL);
            bench.scene("groups.general");
            record(&mut bench);
            bench.until(Bench::has_recorded);
            if !records {
                bench.click("Stop");
                bench.until(|bench| bench.has(PLAY));
            }
            quit(&mut bench);
            bench.settle();
            assert!(bench.has("Quit Clarity Share?"), "{from}");
            bench.click("Keep it");
            bench.settle();
            bench.until(|bench| bench.has(PLAY));
            quit(&mut bench);
            bench.settle();
            assert!(bench.has("Quit Clarity Share?"), "{from} again");
            bench.asked();
            bench.click("Discard and quit");
            bench.settle();
            assert!(bench.asked().contains(&egui::ViewportCommand::Close));
        }
    }
}

const BACK: &str = "Voice message in #general";

#[test]
fn a_voice_message_that_goes_on_elsewhere_can_be_found_and_stopped() {
    let mut bench = window(NORMAL);
    bench.scene("groups.chat-voice-elsewhere");
    assert!(bench.has(BACK) && bench.has(PLAY));
    // On every other page, too.
    bench.keys(Modifiers::COMMAND, Key::Comma);
    bench.settle();
    assert!(bench.has(BACK));
    bench.click(BACK);
    bench.settle();
    // Its card is on the page.
    assert!(bench.has(BOX) && !bench.has(BACK) && bench.has("Speed 1.5×"));
    bench.click_in(Part::Sidebar, "trail-maps");
    bench.settle();
    bench.click("Stop listening");
    bench.settle();
    assert!(!bench.has(BACK));
    bench.click_in(Part::Sidebar, "general");
    bench.settle();
    assert!(!bench.has(BACK) && !bench.has("Speed 1.5×"));
}

#[test]
fn nothing_can_be_played_into_a_recording() {
    let mut bench = window(NORMAL);
    bench.scene("groups.chat-voice-elsewhere");
    let plays = |bench: &Bench<Window>| bench.seen().any(|it| it.name == PLAY && it.enabled);
    assert!(plays(&bench));
    record(&mut bench);
    assert!(bench.has(BACK) && !plays(&bench));
    bench.key(Key::Escape);
    bench.settle();
    assert!(plays(&bench));
    let mut bench = window(NORMAL);
    bench.scene("groups.chat-voice");
    assert!(plays(&bench));
    record(&mut bench);
    assert!(!plays(&bench));
}

#[test]
fn the_recorder_waits_for_the_microphone_before_it_looks_like_recording() {
    let mut bench = window(NORMAL);
    bench.scene("groups.chat-voice-opening");
    let waits = "Waiting for the microphone…";
    assert!(bench.spoken().contains(&waits));
    assert!(
        !bench
            .names()
            .iter()
            .any(|name| name.starts_with("Recording"))
    );
    let mut bench = recording("groups.general");
    bench.until(Bench::has_recorded);
    assert!(bench.spoken().contains(&"Recording.") && !bench.has(waits));
    bench.click("Stop");
    bench.until(|bench| bench.has(PLAY));
    assert!(bench.spoken().contains(&"Recording stopped."));
}

#[test]
fn a_message_that_is_only_a_voice_message_says_so() {
    let mut bench = window(NORMAL);
    bench.scene("groups.chat-voice");
    let names = bench.names();
    let rows = names
        .iter()
        .filter(|name| name.contains(": Voice message ("));
    assert_eq!(rows.count(), 4, "{names:?}");
}
