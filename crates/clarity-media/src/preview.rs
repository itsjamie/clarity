//! A small look at what somebody shares, for themselves. The others get the
//! whole of it.
use crate::{FrameSink, playback::frame_appsink};
use gstreamer::{self as gst, prelude::*};
use std::{
    sync::Mutex,
    time::{Duration, Instant},
};

/// It fits into this, which is sharp enough beside other things on a page.
const WIDTH: i32 = 640;
const HEIGHT: i32 = 360;

/// When to make the next picture.
#[derive(Default)]
struct Pace(Option<Instant>);

impl Pace {
    /// A small picture looks alive with a dozen per second.
    const BETWEEN: Duration = Duration::from_millis(80);

    /// A reader who looks away leaves a picture `unread`, and costs nothing until they are back.
    fn takes(&mut self, now: Instant, unread: bool) -> bool {
        let due = |last| now.saturating_duration_since(last) >= Self::BETWEEN;
        let takes = !unread && self.0.is_none_or(due);
        if takes {
            self.0 = Some(now);
        }
        takes
    }
}

/// Passes everything on as it comes and puts a small copy of some of it into `frames`. A slow
/// reader misses pictures and never holds up the others.
pub(crate) fn tap(frames: FrameSink) -> Result<gst::Element, String> {
    let error = |error: gst::glib::BoolError| error.to_string();
    let bin = gst::parse::bin_from_description(
        &format!(
            "tee name=all ! queue name=some leaky=downstream \
             max-size-buffers=1 max-size-bytes=0 max-size-time=0 \
             ! videoscale method=bilinear2 add-borders=false ! videoconvert \
             ! capsfilter name=small caps=\"video/x-raw,format=RGBA,pixel-aspect-ratio=1/1,\
             width=[2,{WIDTH}],height=[2,{HEIGHT}]\""
        ),
        false,
    )
    .map_err(|error| error.to_string())?;
    let part = |name| bin.by_name(name).ok_or("a part of the preview is missing");
    let (all, some, small) = (part("all")?, part("some")?, part("small")?);

    let pace = Mutex::new(Pace::default());
    let slot = frames.clone();
    some.static_pad("sink")
        .ok_or("the preview has no input")?
        .add_probe(gst::PadProbeType::BUFFER, move |_, _| {
            let mut pace = pace.lock().expect("preview pace");
            match pace.takes(Instant::now(), slot.is_unread()) {
                true => gst::PadProbeReturn::Ok,
                false => gst::PadProbeReturn::Drop,
            }
        });
    let sink = frame_appsink(frames)?;
    // It may never get a picture, and a share must not wait for that.
    sink.set_property("async", false);
    bin.add(&sink).map_err(error)?;
    small.link(&sink).map_err(error)?;

    let input = all.static_pad("sink");
    let output = all.request_pad_simple("src_%u");
    for (name, pad) in [("sink", input), ("src", output)] {
        let pad = pad.ok_or("the preview cannot pass anything on")?;
        let ghost = gst::GhostPad::builder_with_target(&pad)
            .map_err(error)?
            .name(name)
            .build();
        bin.add_pad(&ghost).map_err(error)?;
    }
    Ok(bin.upcast())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{SourceConfig, SyntheticSource, VideoFrame, broadcast::build_source_head};

    #[test]
    fn a_preview_is_made_a_few_times_a_second_and_only_while_somebody_looks() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let mut pace = Pace::default();
        assert!(!pace.takes(at(0), true), "nobody took the last one");
        assert!(pace.takes(at(0), false));
        assert!(!pace.takes(at(79), false));
        assert!(!pace.takes(at(500), true));
        assert!(pace.takes(at(501), false));
        assert!(!pace.takes(at(502), false));
        assert!(pace.takes(at(581), false));
    }

    /// A pattern of this size on its way to others, and its preview.
    fn share(width: u32, height: u32) -> (gst::Pipeline, FrameSink) {
        crate::ensure_gstreamer().unwrap();
        let pattern = SourceConfig::Synthetic(SyntheticSource {
            width,
            height,
            frame_rate: 30,
        });
        let frames = FrameSink::default();
        let source = SourceConfig::Previewed(Box::new(pattern), frames.clone());
        let (events, _events) = tokio::sync::mpsc::unbounded_channel();
        let (mut head, _) = build_source_head(source, 30, &events).unwrap();
        head.push(
            gst::ElementFactory::make("fakesink")
                .name("others")
                .build()
                .unwrap(),
        );
        let pipeline = gst::Pipeline::new();
        pipeline.add_many(&head).unwrap();
        gst::Element::link_many(&head).unwrap();
        pipeline.set_state(gst::State::Playing).unwrap();
        (pipeline, frames)
    }

    fn wait_for_one(frames: &FrameSink) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while !frames.is_unread() {
            assert!(Instant::now() < deadline, "no preview");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// The preview of a pattern of this size, and the size that the others get.
    fn look(width: u32, height: u32) -> (VideoFrame, (i32, i32)) {
        let (pipeline, frames) = share(width, height);
        wait_for_one(&frames);
        let others = pipeline.by_name("others").unwrap();
        let caps = others.static_pad("sink").unwrap().current_caps();
        let caps = caps.expect("the others get it too");
        let caps = caps.structure(0).unwrap();
        let size = (caps.get("width").unwrap(), caps.get("height").unwrap());
        pipeline.set_state(gst::State::Null).unwrap();
        (frames.take().unwrap(), size)
    }

    #[test]
    fn no_preview_is_made_while_nobody_takes_the_last_one() {
        let (pipeline, frames) = share(320, 180);
        let small = pipeline.by_name("small").unwrap();
        let (making, made) = std::sync::mpsc::channel();
        let probe = move |_: &gst::Pad, _: &mut gst::PadProbeInfo| {
            let _ = making.send(());
            gst::PadProbeReturn::Ok
        };
        let small = small.static_pad("src").unwrap();
        small.add_probe(gst::PadProbeType::BUFFER, probe);
        wait_for_one(&frames);
        made.try_iter().for_each(drop);
        std::thread::sleep(Pace::BETWEEN * 10);
        // A slow computer may have begun the next one before.
        assert!(made.try_iter().count() <= 1);
        frames.take();
        wait_for_one(&frames);
        pipeline.set_state(gst::State::Null).unwrap();
    }

    #[test]
    fn a_preview_is_small_and_keeps_its_shape_while_the_others_get_all_of_it() {
        for ((width, height), small) in [
            ((1920, 1080), (640, 360)),
            ((3440, 1440), (640, 268)),
            ((1080, 1920), (202, 360)),
            ((720, 720), (360, 360)),
            ((320, 180), (320, 180)),
        ] {
            let (frame, all) = look(width, height);
            let near = |a: u32, b: u32| a.abs_diff(b) <= 1;
            assert!(
                near(frame.width, small.0) && near(frame.height, small.1),
                "{width}x{height} became {}x{}",
                frame.width,
                frame.height
            );
            assert_eq!(frame.data.len(), (frame.width * frame.height * 4) as usize);
            assert_eq!(all, (width as i32, height as i32));
        }
    }
}
