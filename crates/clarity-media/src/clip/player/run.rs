//! A track on its way through a decoder of GStreamer, from one place on.
use super::Wake;
use crate::teardown::spawn_teardown;
use gstreamer::{self as gst, ClockTime, glib, prelude::*};
use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::Duration,
};

/// It decodes only as much as somebody takes, one packet after the other. Dropping it does
/// not wait for the packet that is being decoded.
pub(super) struct Run {
    pipeline: gst::Pipeline,
    /// Holds what was decoded until somebody takes it.
    pub(super) out: gst::Element,
    given: Arc<AtomicUsize>,
    broken: Arc<AtomicBool>,
}

/// What is decoded before `stamp` is thrown away. That is the time of the track that
/// belongs to `place`.
pub(super) struct Start {
    pub(super) stamp: Duration,
    pub(super) place: Duration,
    pub(super) speed: f64,
}

impl Run {
    /// The chain is all that stands between the packets and what comes out.
    pub(super) fn new(chain: &str, wake: &Wake) -> Result<Self, glib::Error> {
        let pipeline = gst::parse::launch(&format!(
            "appsrc name=packets format=time handle-segment-change=true ! {chain} \
             ! appsink name=out sync=false emit-signals=true enable-last-sample=false"
        ))?;
        let pipeline = pipeline
            .downcast::<gst::Pipeline>()
            .expect("several elements are a pipeline");
        let broken = Arc::new(AtomicBool::new(false));
        let (failed, wake) = (broken.clone(), wake.clone());
        let bus = pipeline.bus().expect("pipelines have a bus");
        bus.set_sync_handler(move |_, message| {
            if let gst::MessageView::Error(error) = message.view() {
                tracing::debug!(error = %error.error(), "a clip has a damaged part");
                failed.store(true, Ordering::Release);
                wake.wake();
            }
            gst::BusSyncReply::Drop
        });
        Ok(Self {
            out: pipeline.by_name("out").expect("it was named"),
            pipeline,
            given: Arc::default(),
            broken,
        })
    }

    pub(super) fn go(
        &self,
        caps: gst::Caps,
        start: &Start,
        packets: impl Iterator<Item = gst::Buffer> + Send + 'static,
    ) {
        let mut segment = gst::FormattedSegment::<ClockTime>::new();
        segment.set_rate(start.speed);
        segment.set_start(clock(start.stamp));
        segment.set_position(clock(start.stamp));
        segment.set_time(clock(start.place));
        let feed = Mutex::new((packets, Some(segment)));
        let given = self.given.clone();
        let packets = self.pipeline.by_name("packets").expect("it was named");
        // It only asks once the decoder is done with the packet before.
        packets.connect("need-data", false, move |args| {
            let appsrc = args[0].get::<gst::Element>().ok()?;
            let (packets, segment) = &mut *feed.lock().expect("packets");
            let _: gst::FlowReturn = match (packets.next(), segment.take()) {
                (None, _) => appsrc.emit_by_name("end-of-stream", &[]),
                (Some(packet), segment) => {
                    given.fetch_add(1, Ordering::AcqRel);
                    match segment {
                        None => appsrc.emit_by_name("push-buffer", &[&packet]),
                        Some(segment) => {
                            let first = gst::Sample::builder()
                                .buffer(&packet)
                                .segment(&segment)
                                .caps(&caps)
                                .build();
                            appsrc.emit_by_name("push-sample", &[&first])
                        }
                    }
                }
            };
            None
        });
        if self.pipeline.set_state(gst::State::Playing).is_err() {
            self.broken.store(true, Ordering::Release);
        }
    }

    /// The next thing that was decoded, if there is one already.
    pub(super) fn take(&self) -> Option<gst::Sample> {
        self.out.emit_by_name("try-pull-sample", &[&0_u64])
    }

    /// How many packets the decoder got. If it is broken, the last one was damaged.
    pub(super) fn given(&self) -> usize {
        self.given.load(Ordering::Acquire)
    }

    pub(super) fn is_broken(&self) -> bool {
        self.broken.load(Ordering::Acquire)
    }

    /// Everything was decoded and taken.
    pub(super) fn is_over(&self) -> bool {
        self.given() > 0 && self.out.property("eos")
    }
}

impl Drop for Run {
    fn drop(&mut self) {
        let pipeline = self.pipeline.clone();
        spawn_teardown("clip-decoder", move || {
            let _ = pipeline.set_state(gst::State::Null);
        });
    }
}

pub(super) fn clock(time: Duration) -> ClockTime {
    ClockTime::try_from(time).unwrap_or(ClockTime::MAX)
}

#[cfg(test)]
mod tests {
    use super::{
        super::tests::{eventually, ms},
        *,
    };

    /// Otherwise every seek would keep a decoder with its threads.
    #[test]
    fn dropping_it_closes_the_decoder() {
        crate::ensure_gstreamer().unwrap();
        let run = Run::new("identity", &Wake::new().0).unwrap();
        let start = Start {
            stamp: ms(0),
            place: ms(0),
            speed: 1.0,
        };
        let packets = std::iter::repeat_with(|| gst::Buffer::from_slice([0]));
        run.go(gst::Caps::new_empty_simple("some/thing"), &start, packets);
        eventually("it works", || run.take().is_some());
        let pipeline = run.pipeline.clone();
        drop(run);
        eventually("it is closed", || {
            pipeline.current_state() == gst::State::Null
        });
    }
}
