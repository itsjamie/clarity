//! The elements that record, and what they tell the [`Take`](super::Take).
use super::{
    RecordingProblem, Shared,
    arrival::Arrival,
    film::{Film, PICTURE},
    lock, mix,
    take::{Encoded, Source, Track},
};
use crate::{
    CaptureStream, SourceConfig, VoiceDevices, VoiceInput,
    broadcast::{BroadcastEvent, SCREEN_SOURCE, build_source_head, fit_within_capture_ceiling},
    clip::{OpusHead, Packet},
    voice_tx::sound_source,
};
use gstreamer::{self as gst, prelude::*};
use std::{
    sync::{Arc, Mutex},
    thread,
    time::{Duration, Instant},
};
use tokio::sync::mpsc;

/// Sound waits here while the encoder is busy. No word may get lost.
pub(super) const WAIT: &str = "queue max-size-time=2000000000 max-size-buffers=0 max-size-bytes=0";
/// Packets are taken before they get here.
pub(super) const END: &str = "fakesink sync=false async=false enable-last-sample=false";

/// The newest picture waits for the encoder, and replaces one that still waits. So a
/// computer that is too slow loses pictures and never falls behind.
///
/// These settings take the least processor time that still looks good. On a Ryzen 9 9950X3D
/// a whole recording takes a third of a core while the screen stands still, half of one
/// while text scrolls and four fifths for a game. A constant rate would blur every key
/// frame of a screen that stands still. The recording says how coarse the pictures get.
const PICTURES: &str = "queue name=film leaky=downstream \
     max-size-buffers=1 max-size-bytes=0 max-size-time=0 \
     ! videoscale method=bilinear2 ! videoconvert ! capsfilter name=fit \
     ! vp9enc name=pictures deadline=1 cpu-used=9 threads=4 lag-in-frames=0 timebase=1/90000 \
       end-usage=vbr target-bitrate=3000000 keyframe-max-dist=1000";

/// The devices of one recording. Dropping them closes them.
pub(super) struct Devices {
    pub(super) pipeline: gst::Pipeline,
    pub(super) screen: Option<Screen>,
}

pub(super) struct Screen {
    capture: Vec<gst::Element>,
    /// Says when a window was closed.
    pub(super) events: mpsc::UnboundedReceiver<BroadcastEvent>,
    /// The system's permission has to outlast the capture.
    pub(super) grant: Option<CaptureStream>,
}

impl Devices {
    /// Opens them, as long as somebody wants that. One that does not open says so to the
    /// recording before this fails.
    pub(super) fn start(&self, take: &Shared) -> Result<(), RecordingProblem> {
        let wanted = || {
            let wanted = lock(take).opens(Instant::now());
            wanted.then_some(()).ok_or(RecordingProblem::Stopped)
        };
        // A driver can take seconds for the first step. Nothing listens before the second.
        for state in [gst::State::Ready, gst::State::Playing] {
            wanted()?;
            let started = self.pipeline.set_state(state);
            started.map_err(|_| RecordingProblem::Runtime)?;
        }
        // The pictures come last. So a sound that does not open is known before anything
        // is recorded.
        if let Some(Screen { capture, .. }) = &self.screen {
            wanted()?;
            put_before(&self.pipeline, capture, "film")?;
            for element in capture.iter().rev() {
                let started = element.sync_state_with_parent();
                started.map_err(|_| RecordingProblem::Screen)?;
            }
        }
        Ok(())
    }

    /// Whether the captured window or display is gone. Some drivers say nothing when a
    /// display was disconnected.
    pub(super) fn closed(&mut self) -> bool {
        self.screen.as_mut().is_some_and(|screen| {
            let gone = screen.grant.as_ref().is_some_and(|grant| !grant.is_live());
            gone || screen.events.try_recv().is_ok()
        })
    }
}

impl Drop for Devices {
    fn drop(&mut self) {
        let _ = self.pipeline.set_state(gst::State::Null);
    }
}

/// How long the devices of this element have been open.
pub(super) fn now(element: &impl IsA<gst::Element>) -> Duration {
    element.current_running_time().unwrap_or_default().into()
}

fn voice_parts(input: &VoiceInput) -> String {
    format!(
        "{} name=microphone ! {WAIT} ! {} \
         ! opusenc name=sound audio-type=voice bitrate=32000 ! {END}",
        input.source(),
        input.processing().chain(),
    )
}

/// Without the sources of the pictures and of the app's sound.
fn screen_parts(app: bool, microphone: Option<&VoiceInput>) -> String {
    let mut parts = format!("{PICTURES} ! {END} ");
    if app || microphone.is_some() {
        parts += &mix::description(app, microphone);
    }
    parts
}

pub(super) fn voice_gap() -> Option<String> {
    gap(&voice_parts(&VoiceInput::DEFAULT))
}

/// An app's sound comes from the same element as the pictures or as a microphone.
pub(super) fn screen_gap() -> Option<String> {
    let parts = screen_parts(true, Some(&VoiceInput::DEFAULT));
    gap(&format!("{parts} {SCREEN_SOURCE}"))
}

/// The first element of a description that is not there or does not load.
pub(super) fn gap(parts: &str) -> Option<String> {
    if crate::ensure_gstreamer().is_err() {
        return Some("gstreamer".into());
    }
    let mut context = gst::ParseContext::new();
    let _ = gst::parse::launch_full(parts, Some(&mut context), gst::ParseFlags::empty());
    context.missing_elements().into_iter().next()
}

pub(super) fn voice(input: &VoiceInput, take: &Shared) -> Result<Devices, RecordingProblem> {
    let devices = launch(&voice_parts(input))?;
    let pipeline = &devices.pipeline;
    choose(pipeline, input, take)?;
    keep_sound(pipeline, take)?;
    watch(pipeline, Source::Microphone, take)?;
    Ok(devices)
}

pub(super) fn screen(
    source: SourceConfig,
    sound: Option<&str>,
    microphone: Option<&VoiceInput>,
    take: &Shared,
) -> Result<Devices, RecordingProblem> {
    let mut devices = launch(&screen_parts(sound.is_some(), microphone))?;
    let pipeline = &devices.pipeline;
    if let Some(target) = sound {
        let test = source.element() == "videotestsrc";
        let app = sound_source(test, target).map_err(|_| RecordingProblem::AppSound)?;
        app.set_property("name", "app");
        put_before(pipeline, &[app], "heard")?;
    }
    if let Some(input) = microphone {
        choose(pipeline, input, take)?;
        if sound.is_some() {
            mix::step_back(pipeline).ok_or(RecordingProblem::Runtime)?;
        }
    }
    if sound.is_some() || microphone.is_some() {
        keep_sound(pipeline, take)?;
    }
    keep_pictures(pipeline, take)?;
    watch(pipeline, Source::Screen, take)?;

    let (send, events) = mpsc::unbounded_channel();
    let capture = build_source_head(source, 30, &send);
    let (capture, grant) = capture.map_err(|_| RecordingProblem::Runtime)?;
    devices.screen = Some(Screen {
        capture,
        events,
        grant,
    });
    Ok(devices)
}

fn launch(description: &str) -> Result<Devices, RecordingProblem> {
    crate::ensure_gstreamer().map_err(|_| RecordingProblem::Runtime)?;
    let pipeline = gst::parse::launch(description)
        .inspect_err(|error| tracing::warn!(%error, "a recording lacks a part"))
        .ok()
        .and_then(|element| element.downcast::<gst::Pipeline>().ok())
        .ok_or(RecordingProblem::Runtime)?;
    // It goes on when a device stops.
    pipeline.use_clock(Some(&gst::SystemClock::obtain()));
    Ok(Devices {
        pipeline,
        screen: None,
    })
}

/// Sets the microphone to the chosen one, and follows what it delivers.
///
/// Windows says when that one is gone. Elsewhere the sound server goes on with another one
/// without a word. So there it is looked for before it opens and as long as it is open, as
/// in a call.
fn choose(
    pipeline: &gst::Pipeline,
    input: &VoiceInput,
    take: &Shared,
) -> Result<(), RecordingProblem> {
    let microphone = part(pipeline, "microphone")?;
    let set = input.configure(&microphone);
    set.map_err(|()| RecordingProblem::Microphone)?;
    time(&microphone)?;
    listen(pipeline, take)?;
    if let VoiceInput::Microphone {
        device: Some(device),
        ..
    } = input
        && !cfg!(windows)
    {
        let device = device.clone();
        let there = move || VoiceDevices::discover().is_ok_and(|now| now.inputs.contains(&device));
        look_after(pipeline, take, Duration::from_secs(2), there)?;
    }
    Ok(())
}

/// Gives everything that a microphone delivers its right time.
fn time(microphone: &gst::Element) -> Result<(), RecordingProblem> {
    let clock = microphone.downgrade();
    let arrival = Mutex::new(Arrival::default());
    let place = move |buffer: &mut gst::Buffer| {
        let now = now(&clock.upgrade()?);
        let (at, length) = (buffer.pts()?.into(), buffer.duration()?.into());
        let at = arrival.lock().expect("arrival").place(at, length, now)?;
        let at = gst::ClockTime::from_nseconds(at.as_nanos() as u64);
        buffer.make_mut().set_pts(at);
        Some(())
    };
    // Not at the microphone itself, where the tests change what it delivers.
    let next = pad(microphone, "src")?.peer();
    let next = next.ok_or(RecordingProblem::Runtime)?;
    next.add_probe(gst::PadProbeType::BUFFER, move |_, info| {
        pass(info.buffer_mut().and_then(&place).is_some())
    });
    Ok(())
}

/// Tells the recording what comes from the microphone. That counts behind the cleanup,
/// which can take a while for its first sound.
fn listen(pipeline: &gst::Pipeline, take: &Shared) -> Result<(), RecordingProblem> {
    let take = take.clone();
    let clean = pad(&part(pipeline, "processing")?, "src")?;
    clean.add_probe(gst::PadProbeType::BUFFER, move |_, info| {
        if let Some(at) = info.buffer().and_then(|buffer| buffer.pts()) {
            lock(&take).microphone(at.into());
        }
        gst::PadProbeReturn::Ok
    });
    Ok(())
}

/// Loses the microphone once it is not there any more.
pub(super) fn look_after(
    pipeline: &gst::Pipeline,
    take: &Shared,
    every: Duration,
    there: impl Fn() -> bool + Send + 'static,
) -> Result<(), RecordingProblem> {
    if !there() {
        return Err(RecordingProblem::Microphone);
    }
    let (pipeline, take) = (pipeline.downgrade(), Arc::downgrade(take));
    let look = move || {
        thread::sleep(every);
        let gone = !there();
        let (pipeline, take) = (pipeline.upgrade()?, take.upgrade()?);
        if gone {
            lock(&take).lost(Source::Microphone, now(&pipeline));
        }
        Some(())
    };
    let looks = thread::Builder::new().name("recorder-look".into());
    let looks = looks.spawn(move || while look().is_some() {});
    looks.map(drop).map_err(|_| RecordingProblem::Runtime)
}

fn put_before(
    pipeline: &gst::Pipeline,
    elements: &[gst::Element],
    name: &str,
) -> Result<(), RecordingProblem> {
    let next = part(pipeline, name)?;
    let put = || {
        pipeline.add_many(elements).ok()?;
        gst::Element::link_many(elements.iter().chain([&next])).ok()
    };
    put().ok_or(RecordingProblem::Runtime)
}

fn part(pipeline: &gst::Pipeline, name: &str) -> Result<gst::Element, RecordingProblem> {
    pipeline.by_name(name).ok_or(RecordingProblem::Runtime)
}

fn pad(element: &gst::Element, name: &str) -> Result<gst::Pad, RecordingProblem> {
    element.static_pad(name).ok_or(RecordingProblem::Runtime)
}

/// Reports a source that fails. `main` is the one that all other parts belong to.
fn watch(pipeline: &gst::Pipeline, main: Source, take: &Shared) -> Result<(), RecordingProblem> {
    let (clock, take) = (pipeline.downgrade(), take.clone());
    let bus = pipeline.bus().ok_or(RecordingProblem::Runtime)?;
    bus.set_sync_handler(move |_, message| {
        if let gst::MessageView::Error(error) = message.view()
            && let Some(clock) = clock.upgrade()
        {
            tracing::warn!(error = %error.error(), "a recording lost a part");
            let source = message.src().and_then(source_with);
            lock(&take).lost(source.unwrap_or(main), now(&clock));
        }
        gst::BusSyncReply::Drop
    });
    Ok(())
}

/// The named source that this is a part of.
fn source_with(part: &gst::Object) -> Option<Source> {
    let mut parents = std::iter::successors(Some(part.clone()), |part| part.parent());
    parents.find_map(|part| match part.name().as_str() {
        "microphone" => Some(Source::Microphone),
        "app" => Some(Source::App),
        _ => None,
    })
}

/// Hands sound to the encoder named `sound`, and its packets to the recording.
fn keep_sound(pipeline: &gst::Pipeline, take: &Shared) -> Result<(), RecordingProblem> {
    let encoder = part(pipeline, "sound")?;
    let raw = take.clone();
    pad(&encoder, "sink")?.add_probe(gst::PadProbeType::BUFFER, move |_, info| {
        pass(info.buffer().is_some_and(|buffer| {
            let (Some(at), Ok(pcm)) = (buffer.pts(), buffer.map_readable()) else {
                return false;
            };
            lock(&raw).sound(at.into(), &pcm)
        }))
    });
    keep_packets(&encoder, Track::Sound, take)
}

/// Hands pictures to the encoder named `pictures`, and its packets to the recording.
fn keep_pictures(pipeline: &gst::Pipeline, take: &Shared) -> Result<(), RecordingProblem> {
    let encoder = part(pipeline, "pictures")?;
    let (fit, vp9) = (part(pipeline, "fit")?, encoder.clone());
    let (film, raw) = (Mutex::new(Film::default()), take.clone());
    let see = move |pad: &gst::Pad, buffer: &mut gst::Buffer| {
        let at = buffer.pts()?.into();
        let coarse = lock(&raw).picture(at)?;
        if film.lock().expect("film").takes(at)? {
            // Another size can only begin with a key frame. Up to the next one the
            // pictures of a window that changed get borders.
            fit.set_property("caps", size(pad)?);
            let key = gst::Structure::new_empty("GstForceKeyUnit");
            vp9.send_event(gst::event::CustomUpstream::new(key));
        }
        // Every change sets the encoder up again.
        if vp9.property::<i32>("min-quantizer") != coarse {
            vp9.set_property("min-quantizer", coarse);
        }
        // Not every source says how long a picture lasts.
        let length = gst::ClockTime::from_nseconds(PICTURE.as_nanos() as u64);
        buffer.make_mut().set_duration(length);
        Some(())
    };
    let newest = pad(&part(pipeline, "film")?, "src")?;
    newest.add_probe(gst::PadProbeType::BUFFER, move |pad, info| {
        let seen = info.buffer_mut().and_then(|buffer| see(pad, buffer));
        pass(seen.is_some())
    });
    keep_packets(&encoder, Track::Pictures, take)
}

/// What the encoder gets: the size of the captured pictures if that fits into full HD,
/// and otherwise the largest that does.
fn size(captured: &gst::Pad) -> Option<gst::Caps> {
    let caps = captured.current_caps()?;
    let side = |name| caps.structure(0)?.get(name).ok();
    let (width, height) =
        fit_within_capture_ceiling(side("width")?, side("height")?, (1_920, 1_080));
    let caps = gst::Caps::builder("video/x-raw")
        .field("format", "I420")
        .field("width", width)
        .field("height", height)
        .field("pixel-aspect-ratio", gst::Fraction::new(1, 1))
        .field("colorimetry", crate::colors::OURS);
    Some(caps.build())
}

fn pass(wanted: bool) -> gst::PadProbeReturn {
    if wanted {
        gst::PadProbeReturn::Ok
    } else {
        gst::PadProbeReturn::Drop
    }
}

fn keep_packets(
    encoder: &gst::Element,
    track: Track,
    take: &Shared,
) -> Result<(), RecordingProblem> {
    let (clock, take) = (encoder.downgrade(), take.clone());
    let kinds = gst::PadProbeType::BUFFER | gst::PadProbeType::EVENT_DOWNSTREAM;
    pad(encoder, "src")?.add_probe(kinds, move |pad, info| {
        if let Some(buffer) = info.buffer()
            && let Some((encoded, packet)) = packet(pad, buffer)
        {
            lock(&take).packet(encoded, packet);
        }
        let over = |event: &gst::Event| event.type_() == gst::EventType::Eos;
        if info.event().is_some_and(over)
            && let Some(encoder) = clock.upgrade()
        {
            lock(&take).dry(track, now(&encoder));
        }
        gst::PadProbeReturn::Ok
    });
    Ok(())
}

/// None if the encoder says too little about it, which it never does.
fn packet(pad: &gst::Pad, buffer: &gst::Buffer) -> Option<(Encoded, Packet)> {
    let caps = pad.current_caps()?;
    let about = caps.structure(0)?;
    let encoded = if let Ok(headers) = about.get::<gst::ArrayRef>("streamheader") {
        let head = headers.first()?.get::<gst::Buffer>().ok()?;
        Encoded::Sound(OpusHead::read(&head.map_readable().ok()?)?)
    } else {
        let side = |name| about.get::<i32>(name).ok()?.try_into().ok();
        Encoded::Picture {
            size: (side("width")?, side("height")?),
            key: !buffer.flags().contains(gst::BufferFlags::DELTA_UNIT),
        }
    };
    let packet = Packet {
        at: buffer.pts()?.into(),
        length: buffer.duration()?.into(),
        data: buffer.map_readable().ok()?.to_vec(),
    };
    Some((encoded, packet))
}
