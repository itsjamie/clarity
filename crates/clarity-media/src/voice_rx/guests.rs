//! Other sound of the app that plays during a call, such as a voice message.
//!
//! Echo cancellation takes out of the microphone what the call plays, and knows of nothing else.
//! Sound that went to the speakers beside the call would come back to the others through the
//! microphone. So it joins the mix of the call, which has these speakers open already.
use super::{Speakers, VoiceOutput, detach, link_mixer};
use gstreamer::{self as gst, ClockTime, prelude::*};
use std::sync::Mutex;

/// The calls that are going on.
static CALLS: Mutex<Vec<CallMix>> = Mutex::new(Vec::new());

/// Everything that a call plays.
#[derive(Clone)]
pub(crate) struct CallMix {
    pipeline: gst::Pipeline,
    speakers: Speakers,
    output: VoiceOutput,
}

impl PartialEq for CallMix {
    fn eq(&self, other: &Self) -> bool {
        self.pipeline == other.pipeline
    }
}

impl CallMix {
    /// The call that plays through these speakers.
    pub(crate) fn to(output: &VoiceOutput) -> Option<Self> {
        if !matches!(output, VoiceOutput::Speakers(_)) {
            return None;
        }
        let calls = CALLS.lock().expect("calls");
        calls.iter().find(|call| call.output == *output).cloned()
    }

    /// Adds sound in [`PCM`](super::PCM) that comes when it is due.
    pub(crate) fn join(&self, sound: &gst::Bin) -> Option<()> {
        self.pipeline.add(sound).ok()?;
        let joined = link_mixer(&self.pipeline, sound).is_ok();
        if !joined || sound.sync_state_with_parent().is_err() {
            self.leave(sound);
            return None;
        }
        Some(())
    }

    pub(crate) fn leave(&self, sound: &gst::Bin) {
        detach(&self.pipeline, sound.upcast_ref());
    }

    /// Its time is what the sound is stamped with.
    pub(crate) fn pipeline(&self) -> &gst::Pipeline {
        &self.pipeline
    }

    /// Up to where the mix was played.
    pub(crate) fn played(&self) -> Option<ClockTime> {
        self.speakers.played()
    }
}

/// Keeps a call among those that are going on.
pub(super) struct Listed(gst::Pipeline);

impl Listed {
    pub(super) fn new(pipeline: &gst::Pipeline, speakers: &Speakers, output: VoiceOutput) -> Self {
        CALLS.lock().expect("calls").push(CallMix {
            pipeline: pipeline.clone(),
            speakers: speakers.clone(),
            output,
        });
        Self(pipeline.clone())
    }

    /// The call plays through others from now on.
    pub(super) fn moved(&self, output: &VoiceOutput) {
        let mut calls = CALLS.lock().expect("calls");
        if let Some(call) = calls.iter_mut().find(|call| call.pipeline == self.0) {
            call.output = output.clone();
        }
    }
}

impl Drop for Listed {
    fn drop(&mut self) {
        CALLS
            .lock()
            .expect("calls")
            .retain(|call| call.pipeline != self.0);
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::{AudioDevice, VoiceReceiver, voice_rx::PCM, voice_tx::Echo};
    use std::{
        sync::{
            Arc,
            atomic::{AtomicUsize, Ordering},
            mpsc,
        },
        thread,
        time::Duration,
    };

    /// A call with nobody in it. The app believes that it plays through this output, but its
    /// sound goes nowhere.
    pub(crate) struct EmptyCall {
        _listed: Listed,
        pipeline: gst::Pipeline,
        /// Takes the sound when real ones would play it.
        pub(crate) speakers: gst::Element,
        /// What echo cancellation knows of.
        pub(crate) reference: gst::Element,
    }

    impl EmptyCall {
        pub(crate) fn new(output: &VoiceOutput) -> Self {
            crate::ensure_gstreamer().unwrap();
            let (pipeline, speakers) = VoiceOutput::Test.playback(&Echo::new()).unwrap();
            let end = pipeline.by_name("played").unwrap().static_pad("src");
            let sink = end.unwrap().peer().unwrap().parent_element().unwrap();
            sink.set_property("sync", true);
            let weak = pipeline.downgrade();
            pipeline.bus().unwrap().set_sync_handler(move |_, message| {
                if let gst::MessageView::Latency(_) = message.view()
                    && let Some(pipeline) = weak.upgrade()
                {
                    pipeline.call_async(|pipeline| {
                        // As in a real call, which can have ended by then.
                        let _ = pipeline.recalculate_latency();
                    });
                }
                gst::BusSyncReply::Drop
            });
            pipeline.set_state(gst::State::Playing).unwrap();
            Self {
                _listed: Listed::new(&pipeline, &speakers, output.clone()),
                speakers: sink,
                reference: pipeline.by_name("reference").unwrap(),
                pipeline,
            }
        }

        /// How many others play through it. One input of the mix is its own silence.
        pub(crate) fn guests(&self) -> usize {
            let mix = self.pipeline.by_name("mix").unwrap();
            usize::from(mix.num_sink_pads()) - 1
        }
    }

    impl Drop for EmptyCall {
        fn drop(&mut self) {
            let _ = self.pipeline.set_state(gst::State::Null);
        }
    }

    /// Its sinks stop first. From then on the mixer takes no more sound.
    #[test]
    fn sound_leaves_a_call_that_has_begun_to_end() {
        let speakers = AudioDevice::speakers("clarity-missing-call".into(), "Missing".into());
        let output = VoiceOutput::Speakers(Some(speakers));
        let call = EmptyCall::new(&output);
        let tone =
            format!("audiotestsrc is-live=true samplesperbuffer=480 ! capsfilter caps=\"{PCM}\"");
        let sound = gst::parse::bin_from_description(&tone, true).unwrap();
        let count = Arc::new(AtomicUsize::new(0));
        let parts = count.clone();
        let end = sound.static_pad("src").unwrap();
        end.add_probe(gst::PadProbeType::BUFFER, move |_, _| {
            parts.fetch_add(1, Ordering::Relaxed);
            gst::PadProbeReturn::Ok
        });
        let flows = |within| {
            let before = count.load(Ordering::Relaxed);
            thread::sleep(Duration::from_millis(within));
            count.load(Ordering::Relaxed) > before
        };
        let mix = CallMix::to(&output).unwrap();
        mix.join(&sound).unwrap();
        while !flows(20) {}
        call.reference.set_state(gst::State::Paused).unwrap();
        while flows(200) {}
        // The call takes the next step while the sound is about to leave.
        let pipeline = call.pipeline.clone();
        end.connect_unlinked(move |_, _| {
            pipeline.set_state(gst::State::Paused).unwrap();
        });
        let (left, waits) = mpsc::channel();
        let gone = sound.clone();
        let leaving = thread::spawn(move || {
            mix.leave(&sound);
            left.send(()).unwrap();
        });
        let waited = waits.recv_timeout(Duration::from_secs(5));
        // Or a failure would never end either.
        call.reference.set_state(gst::State::Playing).unwrap();
        leaving.join().unwrap();
        waited.expect("it waits for the mixer");
        assert_eq!(call.guests(), 0);
        assert_eq!(gone.current_state(), gst::State::Null, "it began again");
    }

    #[test]
    fn a_call_is_listed_with_the_speakers_it_plays_through_until_it_ends() {
        let ice = clarity_protocol::IceConfiguration {
            ice_servers: vec![],
            expires_at: String::new(),
        };
        let (call, _events) = VoiceReceiver::new(&ice, VoiceOutput::Test).unwrap();
        let pipeline = call.pipeline.clone();
        let output = || {
            let calls = CALLS.lock().unwrap();
            let call = calls.iter().find(|listed| listed.pipeline == pipeline);
            call.map(|call| call.output.clone())
        };
        assert!(output() == Some(VoiceOutput::Test));
        call.use_output(&VoiceOutput::Silent).unwrap();
        assert!(output() == Some(VoiceOutput::Silent));
        drop(call);
        assert!(output().is_none());
    }
}
