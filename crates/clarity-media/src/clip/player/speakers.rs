//! Where the sound of a player goes.
use super::Wake;
use crate::{
    VoiceOutput,
    teardown::spawn_teardown,
    voice_rx::{CallMix, PCM},
};
use gstreamer::{self as gst, ClockTime, prelude::*};
use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::Instant,
};

/// 10 ms of [`PCM`], as much as a mixer makes at a time. Sound comes in parts that are no longer,
/// so that little of it is on its way when it has to stop.
pub(super) static SILENCE: [u8; 1_920] = [0; 1_920];
/// How long before it is due a device gets its sound, so that a busy computer makes no hole.
const EARLY: ClockTime = ClockTime::from_mseconds(60);

/// How far a device is.
///
/// - `Opening` until it took the first silence.
/// - `Open`. The mix of a call always is.
/// - `Lost`: it did not open, failed or was unplugged. Terminal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Device {
    Opening,
    Open,
    Lost,
}

impl Device {
    fn opened(&mut self) {
        if *self == Self::Opening {
            *self = Self::Open;
        }
    }

    fn lost(&mut self) {
        *self = Self::Lost;
    }
}

/// How the sound gets there.
#[derive(Clone)]
enum Way {
    /// Through a pipeline for this player alone. The position of its end says what is heard.
    Own(gst::Pipeline, gst::Pad),
    /// Through the mix of a call. Its echo cancellation knows only what the call plays.
    Call(CallMix),
}

/// They stay open while a player plays, also when it goes on somewhere else.
pub(super) struct Speakers {
    output: VoiceOutput,
    way: Way,
    sound: gst::Bin,
    device: Arc<Mutex<Device>>,
    /// Only sound with this number is heard.
    entered: Arc<AtomicU64>,
    pub(super) began: Instant,
}

impl Speakers {
    /// None if there are none, or if they fail at once.
    pub(super) fn open(output: &VoiceOutput, wake: &Wake) -> Option<Self> {
        if *output == VoiceOutput::Silent {
            return None;
        }
        let entered = Arc::default();
        let call = CallMix::to(output);
        let sound = source(&entered, call.is_some())?;
        let (way, device) = match call {
            Some(call) => {
                call.join(&sound)?;
                (Way::Call(call), Device::Open)
            }
            None => (own(output, &sound)?, Device::Opening),
        };
        let speakers = Self {
            output: output.clone(),
            way,
            sound,
            device: Arc::new(Mutex::new(device)),
            entered,
            began: Instant::now(),
        };
        if let Way::Own(pipeline, end) = &speakers.way {
            speakers.start(pipeline, end, wake)?;
        }
        Some(speakers)
    }

    /// Opens the device with a little silence. A clip would lose its start meanwhile.
    fn start(&self, pipeline: &gst::Pipeline, end: &gst::Pad, wake: &Wake) -> Option<()> {
        let (device, woken) = (self.device.clone(), wake.clone());
        pipeline.bus()?.set_sync_handler(move |_, message| {
            let lost = match message.view() {
                gst::MessageView::Error(_) => true,
                // They would go on in silence.
                gst::MessageView::Warning(warning) => warning.error().is::<gst::ResourceError>(),
                _ => false,
            };
            if lost {
                device.lock().expect("device").lost();
                woken.wake();
            }
            gst::BusSyncReply::Drop
        });
        let (device, woken) = (self.device.clone(), wake.clone());
        let taken = AtomicU64::new(0);
        end.add_probe(gst::PadProbeType::BUFFER, move |_, _| {
            // The second one only comes once the first one was taken.
            if taken.fetch_add(1, Ordering::Relaxed) == 0 {
                return gst::PadProbeReturn::Ok;
            }
            device.lock().expect("device").opened();
            woken.wake();
            gst::PadProbeReturn::Remove
        })?;
        pipeline.set_state(gst::State::Playing).ok()?;
        let silence = self.entrance();
        for _ in 0..2 {
            let mut part = gst::Buffer::from_slice(SILENCE);
            part.make_mut().set_pts(silence.now());
            silence.push(part)?;
        }
        Some(())
    }

    pub(super) fn device(&self) -> Device {
        *self.device.lock().expect("device")
    }

    /// Whether sound for this output would go the same way.
    pub(super) fn lead_to(&self, output: &VoiceOutput) -> bool {
        let call = CallMix::to(output);
        let same_way = match &self.way {
            Way::Own(..) => call.is_none(),
            Way::Call(present) => call.as_ref() == Some(present),
        };
        same_way && self.output == *output
    }

    pub(super) fn set_gain(&self, gain: f64) {
        let level = self.sound.by_name("level").expect("it was named");
        if level.property::<f64>("volume") != gain {
            level.set_property("volume", gain);
        }
    }

    /// Where the sound leaves the pipeline of its own.
    #[cfg(test)]
    pub(super) fn end(&self) -> gst::Pad {
        match &self.way {
            Way::Own(_, end) => end.clone(),
            Way::Call(_) => panic!("a call plays it"),
        }
    }

    /// Up to where the sound was played, in the time of the pipeline.
    pub(super) fn played(&self) -> Option<ClockTime> {
        match &self.way {
            Way::Own(_, end) => end.query_position(),
            Way::Call(call) => call.played(),
        }
    }

    /// What came so far is no longer heard.
    pub(super) fn hush(&self) {
        self.entered.fetch_add(1, Ordering::AcqRel);
    }

    /// The way in for something new, which replaces what came before it.
    pub(super) fn enter(&self) -> Entrance {
        self.hush();
        if let Way::Own(pipeline, _) = &self.way {
            // A device only knows how long it needs once it is open.
            let _ = pipeline.recalculate_latency();
        }
        self.entrance()
    }

    fn entrance(&self) -> Entrance {
        let pipeline = match &self.way {
            Way::Own(pipeline, _) => pipeline,
            Way::Call(call) => call.pipeline(),
        };
        Entrance {
            pipeline: pipeline.clone(),
            source: self.sound.by_name("source").expect("it was named"),
            number: self.entered.load(Ordering::Acquire),
            entered: self.entered.clone(),
        }
    }
}

impl Drop for Speakers {
    fn drop(&mut self) {
        let (way, sound) = (self.way.clone(), self.sound.clone());
        spawn_teardown("clip-speakers", move || match way {
            Way::Own(pipeline, _) => drop(pipeline.set_state(gst::State::Null)),
            Way::Call(call) => call.leave(&sound),
        });
    }
}

/// The way into the speakers for the sound from one place on.
pub(super) struct Entrance {
    pipeline: gst::Pipeline,
    source: gst::Element,
    number: u64,
    entered: Arc<AtomicU64>,
}

impl Entrance {
    /// What is stamped with this time is due now.
    pub(super) fn now(&self) -> ClockTime {
        self.pipeline.current_running_time().unwrap_or_default()
    }

    /// Waits while there is enough. None once nobody hears it any more.
    pub(super) fn push(&self, mut part: gst::Buffer) -> Option<()> {
        if self.number != self.entered.load(Ordering::Acquire) {
            return None;
        }
        part.make_mut().set_offset(self.number);
        let flow: gst::FlowReturn = self.source.emit_by_name("push-buffer", &[&part]);
        flow.into_result().ok().map(|_| ())
    }
}

/// Takes [`PCM`], and forgets what was replaced before it was heard.
///
/// It also keeps the sound until shortly before it is due. A device of Windows would take half a
/// second at once, and play all of that before anybody heard a mute or another place. A mixer
/// would play what it has after a seek, too, and leave out the beginning of what comes next.
fn source(entered: &Arc<AtomicU64>, for_a_mixer: bool) -> Option<gst::Bin> {
    let early = if for_a_mixer { ClockTime::ZERO } else { EARLY };
    let sound = gst::parse::bin_from_description(
        &format!(
            "appsrc name=source is-live=true format=time caps=\"{PCM}\" block=true max-bytes=0 \
             max-time=150000000 min-latency=0 max-latency=1000000000 \
             ! clocksync ts-offset=-{} ! volume name=level",
            early.nseconds()
        ),
        true,
    )
    .ok()?;
    let entered = entered.clone();
    let pad = sound.by_name("source")?.static_pad("src")?;
    pad.add_probe(gst::PadProbeType::BUFFER, move |_, info| {
        let number = info.buffer().map(|buffer| buffer.offset());
        if number == Some(entered.load(Ordering::Acquire)) {
            gst::PadProbeReturn::Ok
        } else {
            gst::PadProbeReturn::Drop
        }
    })?;
    Some(sound)
}

/// A pipeline for these speakers alone.
fn own(output: &VoiceOutput, sound: &gst::Bin) -> Option<Way> {
    let convert = gst::parse::bin_from_description("audioconvert ! audioresample", true).ok()?;
    let sink = output.sink().ok()?;
    let set = |name: &str, value: gst::glib::Value| {
        if sink.has_property(name) {
            sink.set_property(name, value);
        }
    };
    set("sync", true.to_value());
    // Sound comes well before it is due.
    set("processing-deadline", 0_u64.to_value());
    let pipeline = gst::Pipeline::new();
    // The one that calls use. It also goes on without speakers.
    pipeline.use_clock(Some(&gst::SystemClock::obtain()));
    let parts = [sound.upcast_ref(), convert.upcast_ref(), &sink];
    pipeline.add_many(parts).ok()?;
    gst::Element::link_many(parts).ok()?;
    let end = sink.static_pad("sink")?;
    Some(Way::Own(pipeline, end))
}

#[cfg(test)]
mod tests {
    use super::{
        super::tests::{eventually, nowhere},
        *,
    };
    use crate::voice_rx::EmptyCall;

    fn open() -> Speakers {
        crate::ensure_gstreamer().unwrap();
        Speakers::open(&VoiceOutput::Test, &Wake::new().0).unwrap()
    }

    #[test]
    fn a_device_that_is_lost_does_not_come_back() {
        let mut device = Device::Opening;
        device.opened();
        assert_eq!(device, Device::Open);
        device.opened();
        assert_eq!(device, Device::Open);
        device.lost();
        device.opened();
        assert_eq!(device, Device::Lost);
        let mut device = Device::Opening;
        device.lost();
        assert_eq!(device, Device::Lost, "it never opened");
    }

    #[test]
    fn speakers_that_do_not_exist_are_lost() {
        crate::ensure_gstreamer().unwrap();
        assert!(Speakers::open(&VoiceOutput::Silent, &Wake::new().0).is_none());
        let (wake, woken) = Wake::new();
        if let Some(speakers) = Speakers::open(&nowhere(), &wake) {
            eventually("they are lost", || speakers.device() == Device::Lost);
            woken.recv().unwrap();
        }
    }

    #[test]
    fn sound_goes_to_the_speakers_or_to_the_call_that_has_them() {
        let output = nowhere();
        let mut alone = open();
        assert!(alone.lead_to(&VoiceOutput::Test));
        assert!(!alone.lead_to(&VoiceOutput::Silent));
        alone.output = output.clone();
        assert!(alone.lead_to(&output));
        let call = EmptyCall::new(&output);
        assert!(!alone.lead_to(&output), "a call began");
        let guest = Speakers::open(&output, &Wake::new().0).unwrap();
        assert_eq!(guest.device(), Device::Open);
        assert!(guest.lead_to(&output));
        assert!(!guest.lead_to(&nowhere()));
        drop(call);
        assert!(!guest.lead_to(&output), "the call ended");
        let _next = EmptyCall::new(&output);
        assert!(!guest.lead_to(&output), "that is another call");
    }

    #[test]
    fn what_was_replaced_is_no_longer_taken() {
        let speakers = open();
        let first = speakers.enter();
        let part = || gst::Buffer::from_slice(SILENCE);
        assert!(first.push(part()).is_some());
        let second = speakers.enter();
        assert!(first.push(part()).is_none());
        assert!(second.push(part()).is_some());
        speakers.hush();
        assert!(second.push(part()).is_none());
    }

    /// Nothing that changes could be heard before all of that was played.
    #[test]
    fn a_device_that_would_take_much_gets_little_at_a_time() {
        let speakers = open();
        let device = speakers.end().parent_element().unwrap();
        device.set_property("sync", false);
        let most = Arc::new(AtomicU64::new(0));
        let early = most.clone();
        speakers
            .end()
            .add_probe(gst::PadProbeType::BUFFER, move |pad, info| {
                let due = info.buffer().unwrap().pts().unwrap();
                let now = pad.parent_element().unwrap().current_running_time();
                let ahead = due.saturating_sub(now.unwrap()).mseconds();
                early.fetch_max(ahead, Ordering::Relaxed);
                gst::PadProbeReturn::Ok
            });
        let entrance = speakers.enter();
        let start = entrance.now();
        for part in 0..50 {
            let mut silence = gst::Buffer::from_slice(SILENCE);
            let due = start + ClockTime::from_mseconds(10 * part);
            silence.make_mut().set_pts(due);
            entrance.push(silence).unwrap();
        }
        let most = most.load(Ordering::Relaxed);
        assert!((1..=EARLY.mseconds()).contains(&most), "{most} ms");
    }

    #[test]
    fn dropping_them_closes_the_device() {
        let speakers = open();
        eventually("they open", || speakers.device() == Device::Open);
        let sink = speakers.end().parent_element().unwrap().downgrade();
        drop(speakers);
        eventually("nothing is left", || sink.upgrade().is_none());
    }
}
