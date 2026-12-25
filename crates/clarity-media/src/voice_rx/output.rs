//! One mix for everything a call plays, and the speakers it goes to.
use super::follow::{PROMISE, answer_latency};
use crate::{AudioDevice, VoiceProcessing, voice_devices::SINK, voice_tx::Echo};
use gstreamer::{self as gst, ClockTime, prelude::*};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicU64, Ordering},
};

/// Voices are mono. The sound of a shared screen is not.
pub(crate) const PCM: &str =
    "audio/x-raw,format=S16LE,rate=48000,channels=2,layout=interleaved,channel-mask=(bitmask)0x3";

/// How much sound waits in the speakers of a sound server, in microseconds.
/// GStreamer's own choice is 200 ms, more than everything else together.
const BUFFER: i64 = 60_000;
const PERIOD: i64 = 10_000;

/// How far ahead of the echo its reference comes. An echo that seems to come
/// first cannot be taken out, and a reference that has not been mixed yet is
/// no use either.
const AHEAD: ClockTime = ClockTime::from_mseconds(10);

#[derive(Clone, PartialEq, Eq)]
pub enum VoiceOutput {
    /// These speakers, or the ones the system uses by itself.
    Speakers(Option<AudioDevice>),
    /// Nowhere, while the chosen speakers are gone. No other speakers may say
    /// aloud what was meant for a headset.
    Silent,
    /// Discard decoded audio and report non-silent samples to the test harness.
    Test,
}

impl VoiceOutput {
    pub(crate) fn sink(&self) -> Result<gst::Element, ()> {
        let description = match self {
            // The mixer keeps the time.
            Self::Silent | Self::Test => "fakesink sync=false async=false".to_owned(),
            // Windows moves the default to other speakers by itself. Ones that
            // fail go on in silence and only post a warning.
            Self::Speakers(_) if cfg!(windows) => {
                format!("{SINK} continue-on-error=true async=false")
            }
            Self::Speakers(None) => "autoaudiosink".to_owned(),
            Self::Speakers(Some(_)) => format!("{SINK} async=false"),
        };
        let sink = gst::parse::launch(&description).map_err(|_| ())?;
        if let Self::Speakers(device) = self {
            keep_short(&sink);
            if let Some(device) = device {
                device.apply(&sink)?;
            }
        }
        Ok(sink)
    }

    /// Every voice goes through one mixer, whose sum is also what echo
    /// cancellation takes out of the microphone. Silence of its own keeps the
    /// mixer going when nobody speaks, and keeps it from running ahead with a
    /// voice that waits longer than the others.
    ///
    /// The reference stands beside the speakers. In their way it would expect
    /// the mix long before it comes: the mixer waits for everyone who ever
    /// spoke, so once somebody falls silent, that is as long as it promised.
    /// Speakers only take sound shortly before they play it. The queue keeps
    /// that from holding up the mixer, and with it the reference.
    pub(super) fn playback(&self, echo: &Echo) -> Result<(gst::Pipeline, Speakers), ()> {
        let reference = if VoiceProcessing::echo_supported() {
            "webrtcechoprobe"
        } else {
            "identity silent=true"
        };
        let description = format!(
            "audiomixer name=mix force-live=true ignore-inactive-pads=true min-upstream-latency={} \
             ! {PCM} ! tee name=both \
             both. ! {reference} name={} ! fakesink name=reference sync=false async=false \
             both. ! queue ! audioconvert ! audioresample name=played \
             audiotestsrc is-live=true wave=silence samplesperbuffer=480 ! {PCM} ! mix.",
            PROMISE.nseconds(),
            echo.name,
        );
        let pipeline = gst::parse::launch(&description)
            .map_err(|_| ())?
            .downcast::<gst::Pipeline>()
            .map_err(|_| ())?;
        // Keep one running time even while the microphone source is stopped.
        pipeline.use_clock(Some(&gst::SystemClock::obtain()));
        let end = |name: &str| pipeline.by_name(name)?.static_pad("src");
        answer_latency(&end(&echo.name).ok_or(())?, AHEAD)?;
        let feed = end("played").ok_or(())?;
        let sink = self.sink()?;
        pipeline.add(&sink).map_err(|_| ())?;
        let input = sink.static_pad("sink").ok_or(())?;
        feed.link(&input).map_err(|_| ())?;
        let sinks = Sinks {
            playing: (SpeakersId(0), sink),
            next: None,
        };
        let speakers = Speakers {
            feed,
            sinks: Arc::new(Mutex::new(sinks)),
            choices: Arc::default(),
        };
        Ok((pipeline, speakers))
    }
}

/// Which choice of speakers something is about. A later choice has a higher
/// number, and what an earlier one still says no longer counts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SpeakersId(u64);

/// The speakers that play, and the ones chosen last if they are still opening.
///
/// - `choose` puts others next. They replace an earlier choice that has not
///   played yet.
/// - `give_up` forgets a choice that does not open. The playing ones go on.
/// - `take_over` lets a choice play, once it is open and between two buffers.
/// - What is said about any choice but the present next one changes nothing.
/// - No terminal state.
struct Sinks<T> {
    playing: (SpeakersId, T),
    next: Option<(SpeakersId, T)>,
}

impl<T: Clone> Sinks<T> {
    /// Returns an earlier choice that will never play.
    fn choose(&mut self, id: SpeakersId, sink: T) -> Option<T> {
        self.next.replace((id, sink)).map(|(_, stale)| stale)
    }

    fn give_up(&mut self, id: SpeakersId) {
        self.next.take_if(|next| next.0 == id);
    }

    /// Returns the ones that play no more, and the ones that play now.
    fn take_over(&mut self, id: SpeakersId) -> Option<(T, T)> {
        let next = self.next.take_if(|next| next.0 == id)?;
        let sink = next.1.clone();
        let old = std::mem::replace(&mut self.playing, next);
        Some((old.1, sink))
    }

    fn newest(&self) -> &(SpeakersId, T) {
        self.next.as_ref().unwrap_or(&self.playing)
    }
}

/// The end of a call's pipeline.
#[derive(Clone)]
pub(super) struct Speakers {
    feed: gst::Pad,
    sinks: Arc<Mutex<Sinks<gst::Element>>>,
    choices: Arc<AtomicU64>,
}

impl Speakers {
    pub(super) fn current(&self) -> SpeakersId {
        self.sinks.lock().expect("speakers").newest().0
    }

    /// The choice a message is about, if it comes from the newest speakers.
    pub(super) fn sent(&self, message: &gst::MessageRef) -> Option<SpeakersId> {
        let source = message.src()?;
        let sinks = self.sinks.lock().expect("speakers");
        let (id, sink) = sinks.newest();
        (source == sink.upcast_ref::<gst::Object>() || source.has_as_ancestor(sink)).then_some(*id)
    }

    /// Play through others from now on. The old ones go on until these are
    /// open. No state may change under the lock, because a message sent
    /// meanwhile asks for it.
    pub(super) fn replace(&self, output: &VoiceOutput) -> Result<SpeakersId, ()> {
        let pipe = self.pipeline().ok_or(())?;
        let next = output.sink()?;
        let id = SpeakersId(self.choices.fetch_add(1, Ordering::Relaxed) + 1);
        next.set_locked_state(true);
        pipe.add(&next).map_err(|_| ())?;
        let stale = self
            .sinks
            .lock()
            .expect("speakers")
            .choose(id, next.clone());
        if let Some(stale) = stale {
            retire(&pipe, &stale);
        }
        if next.set_state(gst::State::Ready).is_err() {
            self.sinks.lock().expect("speakers").give_up(id);
            retire(&pipe, &next);
            return Err(());
        }
        let sinks = self.sinks.clone();
        let weak = pipe.downgrade();
        self.feed
            .add_probe(gst::PadProbeType::IDLE, move |feed, _| {
                let change = sinks.lock().expect("speakers").take_over(id);
                if let Some((old, next)) = change
                    && let Some(pipe) = weak.upgrade()
                {
                    if let Some(input) = feed.peer() {
                        let _ = feed.unlink(&input);
                    }
                    let linked = next
                        .static_pad("sink")
                        .is_some_and(|input| feed.link(&input).is_ok());
                    next.set_locked_state(false);
                    if !linked || next.sync_state_with_parent().is_err() {
                        tracing::warn!("the chosen speakers did not start");
                    }
                    retire(&pipe, &old);
                }
                gst::PadProbeReturn::Remove
            });
        Ok(id)
    }

    /// Up to where the mix was played, in the time of the pipeline.
    pub(super) fn played(&self) -> Option<ClockTime> {
        self.feed.peer()?.query_position()
    }

    fn pipeline(&self) -> Option<gst::Pipeline> {
        self.feed
            .parent_element()?
            .parent()?
            .downcast::<gst::Pipeline>()
            .ok()
    }
}

/// Tell the element that opens the speakers to keep little sound there. One
/// that picks them by itself only has that element once it looked. The one for
/// Windows ignores this. It has room for half a second, but the sound of a call
/// only comes when it is due. Others without these settings stay as they are.
fn keep_short(sink: &gst::Element) {
    if cfg!(windows) {
        return;
    }
    let set = |sink: &gst::Element| {
        if sink.has_property_with_type("buffer-time", i64::static_type()) {
            sink.set_property("buffer-time", BUFFER);
            sink.set_property("latency-time", PERIOD);
        }
    };
    set(sink);
    if let Some(picks) = sink.downcast_ref::<gst::Bin>() {
        picks.connect_element_added(move |_, sink| set(sink));
    }
}

/// Closing a device can take a while. The sound must not wait for it.
fn retire(pipe: &gst::Pipeline, sink: &gst::Element) {
    sink.set_locked_state(true);
    let pipe = pipe.clone();
    sink.call_async(move |sink| {
        let _ = sink.set_state(gst::State::Null);
        let _ = pipe.remove(sink);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn playing_first() -> Sinks<&'static str> {
        Sinks {
            playing: (SpeakersId(0), "first"),
            next: None,
        }
    }

    #[test]
    fn chosen_speakers_take_over_once() {
        let mut sinks = playing_first();
        assert_eq!(sinks.choose(SpeakersId(1), "second"), None);
        assert_eq!(sinks.newest(), &(SpeakersId(1), "second"));
        assert_eq!(sinks.playing.1, "first");
        assert_eq!(sinks.take_over(SpeakersId(1)), Some(("first", "second")));
        assert_eq!(sinks.playing, (SpeakersId(1), "second"));
        assert_eq!(sinks.take_over(SpeakersId(1)), None);
        assert_eq!(sinks.newest(), &(SpeakersId(1), "second"));
    }

    #[test]
    fn an_earlier_choice_cannot_start_a_later_one() {
        let mut sinks = playing_first();
        sinks.choose(SpeakersId(1), "second");
        // These are not open yet.
        assert_eq!(sinks.choose(SpeakersId(2), "third"), Some("second"));
        assert_eq!(sinks.take_over(SpeakersId(1)), None);
        assert_eq!(sinks.playing.1, "first");
        assert_eq!(sinks.take_over(SpeakersId(2)), Some(("first", "third")));
    }

    #[test]
    fn speakers_that_do_not_open_leave_the_others_playing() {
        let mut sinks = playing_first();
        sinks.choose(SpeakersId(1), "second");
        sinks.choose(SpeakersId(2), "third");
        sinks.give_up(SpeakersId(1));
        assert_eq!(sinks.newest(), &(SpeakersId(2), "third"));
        sinks.give_up(SpeakersId(2));
        assert_eq!(sinks.take_over(SpeakersId(2)), None);
        assert_eq!(sinks.newest(), &(SpeakersId(0), "first"));
    }
}
