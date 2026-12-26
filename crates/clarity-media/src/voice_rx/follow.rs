//! Follows each voice from the network to the mixer, and puts its frames
//! where [`Voice`] wants them.
use super::hold::{Decoded, Frame, Nanos, SHORTEST, Voice};
use gstreamer::{self as gst, ClockTime, prelude::*};
use std::sync::{Arc, Mutex, MutexGuard};

/// What every voice promises the mixer.
pub(super) const PROMISE: ClockTime = ClockTime::from_nseconds(SHORTEST as u64);

/// The first packet of a line waits as long as its network queue does, before
/// anyone can judge it. That is set for pictures, and would be a word late.
pub(super) fn start_short(queue: &gst::Element) {
    queue.set_property("latency", Voice::first_patience());
}

#[derive(Clone, Default)]
pub(super) struct Follow(Arc<Mutex<Voice>>);

impl Follow {
    fn voice(&self) -> MutexGuard<'_, Voice> {
        self.0.lock().expect("voice")
    }

    /// Somebody else speaks on this line from now on.
    pub(super) fn start_over(&self) {
        self.voice().start_over();
    }

    /// The pad is where packets leave WebRTC, and the branch decodes them.
    pub(super) fn connect(
        &self,
        pipe: &gst::Pipeline,
        pad: &gst::Pad,
        branch: &gst::Bin,
    ) -> Result<(), ()> {
        let end = |name: &str| branch.by_name(name)?.static_pad("src");
        // The elements themselves would answer with their worst case.
        answer_latency(&end("gain").ok_or(())?, PROMISE)?;
        self.judge_packets(pipe, pad)?;
        self.recognize_frames(pad)?;
        self.place_frames(pipe, &end("mixed").ok_or(())?)
    }

    fn judge_packets(&self, pipe: &gst::Pipeline, pad: &gst::Pad) -> Result<(), ()> {
        let queue = network_queue(pad);
        let entry = match &queue {
            Some(queue) => queue.static_pad("sink").ok_or(())?,
            None => {
                // What waited for a lost packet then counts as late, too.
                tracing::warn!("a voice keeps GStreamer's own network queue length");
                pad.clone()
            }
        };
        // The queue owns the pad with this probe.
        let queue = queue.map(|queue| queue.downgrade());
        let (follow, pipe) = (self.clone(), pipe.downgrade());
        on_buffers(&entry, move |_, buffer| {
            let patience = stamp(buffer)
                .zip(running_time(&pipe))
                .and_then(|(stamp, now)| follow.voice().arrived(stamp, now));
            // The queue has not seen this packet yet. It would start over
            // with its times for one that comes later than it waits.
            if let Some(patience) = patience
                && let Some(queue) = queue.as_ref().and_then(|queue| queue.upgrade())
            {
                tracing::debug!(patience, "a voice's hold changed");
                queue.set_property("latency", patience);
            }
        })
    }

    fn recognize_frames(&self, pad: &gst::Pad) -> Result<(), ()> {
        let follow = self.clone();
        on_buffers(pad, move |pad, buffer| {
            if let Some(stamp) = stamp(buffer)
                && let Some(at) = buffer.pts().and_then(|pts| played_at(pad, pts))
            {
                follow.voice().passed(stamp, at);
            }
        })
    }

    fn place_frames(&self, pipe: &gst::Pipeline, mixed: &gst::Pad) -> Result<(), ()> {
        let (follow, pipe) = (self.clone(), pipe.downgrade());
        let missing = Mutex::default();
        let place = move |pad: &gst::Pad, buffer: &mut gst::Buffer| {
            let decoded = Decoded {
                at: played_at(pad, buffer.pts()?)?,
                length: buffer.duration()?.nseconds() as Nanos,
                peak: peak(&buffer.map_readable().ok()?),
            };
            let now = running_time(&pipe)?;
            let frame = follow.voice().frame(&decoded, now);
            let mut missing = missing.lock().expect("missing sound");
            let plays = carry_out(&frame, decoded.at, buffer, &mut missing);
            Some(if plays {
                gst::PadProbeReturn::Ok
            } else {
                gst::PadProbeReturn::Drop
            })
        };
        mixed
            .add_probe(gst::PadProbeType::BUFFER, move |pad, info| {
                let buffer = info.buffer_mut();
                let placed = buffer.and_then(|buffer| place(pad, buffer));
                placed.unwrap_or(gst::PadProbeReturn::Ok)
            })
            .map(|_| ())
            .ok_or(())
    }
}

/// What is missing is the first frame left out since the last one that played,
/// because it would have followed that. True if this one plays.
fn carry_out(
    frame: &Frame,
    decoded: Nanos,
    buffer: &mut gst::Buffer,
    missing: &mut Option<gst::Buffer>,
) -> bool {
    let Frame::Play { at, moved } = *frame else {
        missing.get_or_insert_with(|| buffer.clone());
        return false;
    };
    let missing = missing.take().filter(|_| !moved);
    let buffer = buffer.make_mut();
    let pts = buffer.pts().map_or(0, |pts| pts.nseconds() as Nanos) + at - decoded;
    buffer.set_pts(ClockTime::from_nseconds(pts.max(0) as u64));
    if moved {
        // Or the mixer would go on counting samples for a while.
        buffer.set_flags(gst::BufferFlags::DISCONT);
    }
    if let Some(missing) = missing
        && let Ok(missing) = missing.map_readable()
        && let Ok(mut sound) = buffer.map_writable()
    {
        blend(&missing, &mut sound);
    }
    true
}

fn on_buffers(
    pad: &gst::Pad,
    see: impl Fn(&gst::Pad, &gst::BufferRef) + Send + Sync + 'static,
) -> Result<(), ()> {
    pad.add_probe(gst::PadProbeType::BUFFER, move |pad, info| {
        if let Some(buffer) = info.buffer() {
            see(pad, buffer);
        }
        gst::PadProbeReturn::Ok
    })
    .map(|_| ())
    .ok_or(())
}

/// Answer for everything before this pad: what passes it is late by this much
/// at most.
pub(super) fn answer_latency(pad: &gst::Pad, late: ClockTime) -> Result<(), ()> {
    pad.add_probe(gst::PadProbeType::QUERY_UPSTREAM, move |_, info| {
        if let Some(query) = info.query_mut()
            && let gst::QueryViewMut::Latency(latency) = query.view_mut()
        {
            latency.set(true, late, ClockTime::NONE);
            return gst::PadProbeReturn::Handled;
        }
        gst::PadProbeReturn::Ok
    })
    .map(|_| ())
    .ok_or(())
}

/// The element that sorts this pad's packets and waits for missing ones.
fn network_queue(pad: &gst::Pad) -> Option<gst::Element> {
    let mut pad = pad.clone();
    for _ in 0..12 {
        while let Some(ghost) = pad.downcast_ref::<gst::GhostPad>() {
            pad = ghost.target()?;
        }
        let element = pad.parent_element()?;
        if element.factory()?.name() == "rtpjitterbuffer" {
            return Some(element);
        }
        pad = element.static_pad("sink")?.peer()?;
    }
    None
}

fn running_time(pipe: &gst::glib::WeakRef<gst::Pipeline>) -> Option<Nanos> {
    Some(pipe.upgrade()?.current_running_time()?.nseconds() as Nanos)
}

/// When something with this time is played, on the pipeline's clock.
fn played_at(pad: &gst::Pad, pts: ClockTime) -> Option<Nanos> {
    let segment = pad.sticky_event::<gst::event::Segment>(0)?;
    let segment = segment.segment().downcast_ref::<ClockTime>()?;
    Some(segment.to_running_time(pts)?.nseconds() as Nanos)
}

/// When this packet was spoken, by the sender's clock.
fn stamp(packet: &gst::BufferRef) -> Option<u32> {
    match *packet.map_readable().ok()?.as_slice() {
        [first, _, _, _, a, b, c, d, ..] if first >> 6 == 2 => {
            Some(u32::from_be_bytes([a, b, c, d]))
        }
        _ => None,
    }
}

fn peak(pcm: &[u8]) -> u16 {
    let samples = pcm.as_chunks::<2>().0.iter();
    let loud = samples.map(|sample| i16::from_le_bytes(*sample).unsigned_abs());
    loud.max().unwrap_or(0)
}

/// Begins with one sound and goes over to the other within five milliseconds,
/// so that nobody hears a click where something was left out.
fn blend(from: &[u8], to: &mut [u8]) {
    // The samples of both sides.
    const STEPS: i32 = 480;
    let from = from.as_chunks::<2>().0.iter();
    let to = to.as_chunks_mut::<2>().0.iter_mut();
    for (step, (from, to)) in (0..STEPS).zip(from.zip(to)) {
        let [before, after] = [*from, *to].map(|sample| i32::from(i16::from_le_bytes(sample)));
        let sample = (before * (STEPS - step) + after * step) / STEPS;
        *to = (sample as i16).to_le_bytes();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MS: Nanos = 1_000_000;

    /// A frame of 20 ms with the same value everywhere.
    fn sound(at: Nanos, value: i16) -> gst::Buffer {
        let mut buffer = gst::Buffer::from_slice(value.to_le_bytes().repeat(1_920));
        let fields = buffer.get_mut().unwrap();
        fields.set_pts(ClockTime::from_nseconds((at * MS) as u64));
        buffer
    }

    /// When a frame plays, whether the mixer places it anew, and its first
    /// and last value.
    fn result(buffer: &gst::Buffer) -> (u64, bool, i16, i16) {
        let map = buffer.map_readable().unwrap();
        let samples = map.as_slice().as_chunks::<2>().0;
        let [first, last] = [samples.first(), samples.last()];
        (
            buffer.pts().unwrap().mseconds(),
            buffer.flags().contains(gst::BufferFlags::DISCONT),
            i16::from_le_bytes(*first.unwrap()),
            i16::from_le_bytes(*last.unwrap()),
        )
    }

    #[test]
    fn frames_go_where_they_should_and_a_cut_is_heard_only_once() {
        crate::ensure_gstreamer().unwrap();
        let mut missing = None;
        let mut place = |frame: Frame, at: Nanos, value: i16| {
            let mut buffer = sound(at, value);
            // The pipeline's time is 1000 ms ahead of the stamps here.
            let decoded = (at + 1_000) * MS;
            carry_out(&frame, decoded, &mut buffer, &mut missing).then(|| result(&buffer))
        };
        let play = |at: Nanos, moved| Frame::Play {
            at: (at + 1_000) * MS,
            moved,
        };
        assert_eq!(place(play(20, false), 0, 5), Some((20, false, 5, 5)));
        // What follows a cut begins with the first frame left out.
        assert_eq!(place(Frame::Skip, 20, 100), None);
        assert_eq!(place(Frame::Skip, 40, 200), None);
        assert_eq!(place(play(40, false), 60, 300), Some((40, false, 100, 300)));
        assert_eq!(place(play(60, false), 80, 7), Some((60, false, 7, 7)));
        // After a gap nothing goes on.
        assert_eq!(place(Frame::Skip, 100, 400), None);
        assert_eq!(place(play(500, true), 120, 8), Some((500, true, 8, 8)));
        assert_eq!(place(play(520, false), 140, 9), Some((520, false, 9, 9)));
        assert_eq!(place(play(-2_000, true), 160, 1), Some((0, true, 1, 1)));
    }

    #[test]
    fn a_cut_begins_with_what_would_have_followed() {
        let pcm = |sample: i16| sample.to_le_bytes().repeat(1_920);
        let mut sound = pcm(i16::MIN);
        blend(&pcm(i16::MAX), &mut sound);
        let samples = sound.as_chunks::<2>().0.iter();
        let samples: Vec<_> = samples.map(|both| i16::from_le_bytes(*both)).collect();
        assert_eq!(samples[0], i16::MAX);
        assert!(samples.is_sorted_by(|a, b| a >= b));
        assert!(samples[240].abs() < 200);
        assert_eq!(samples[480..], [i16::MIN; 1_440]);
        // Less than that is no problem.
        blend(&[], &mut sound);
        blend(&pcm(0)[..10], &mut sound);
        assert_eq!(peak(&sound), 32_768);
        assert_eq!(peak(&[]), 0);
    }
}
