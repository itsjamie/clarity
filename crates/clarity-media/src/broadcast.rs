use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use clarity_protocol::{
    CHAT_MAX_BUFFERED_BYTES, CHAT_MAX_PAYLOAD_BYTES, ChatMessage, IceConfiguration,
};
use gstreamer as gst;
use gstreamer::prelude::*;
use gstreamer_sdp as gst_sdp;
use gstreamer_webrtc as gst_webrtc;
use tokio::sync::mpsc;

use crate::capture::CaptureStream;
use crate::ice::{IceEndpoints, RelayRotation, ice_endpoints};
use crate::playback::{
    ChatLink, ConnectionState, FrameSink, TWCC_EXTENSION_URI, chat_opened, frame_appsink,
};
use crate::rate::{self, AdaptiveController, SendRateSampler};
use crate::repair::{self, Again};
use crate::stats::{self, SenderStats, StatsBaseline};
use crate::timers::OnTime;

const STATS_INTERVAL: Duration = Duration::from_secs(2);
/// The idle placeholder's frame size and rate: small and slow, but still a
/// live stream, so RTP, transport feedback, and the preview stay alive while
/// nothing is shared.
const IDLE_WIDTH: i32 = 640;
const IDLE_HEIGHT: i32 = 360;
const IDLE_FRAME_RATE: i32 = 4;
/// The element that captures a real screen: PipeWire behind the desktop
/// portal on Linux, Windows Graphics Capture through the d3d11 plugin on
/// Windows.
#[cfg(not(windows))]
pub(crate) const SCREEN_SOURCE: &str = "pipewiresrc";
#[cfg(windows)]
pub(crate) const SCREEN_SOURCE: &str = "d3d11screencapturesrc";
#[cfg(windows)]
const HDR_SOURCE: &str = "d3d12screencapturesrc";
/// The full Opus bitrate reserved for audio on each viewer's transport; the
/// congestion estimate covers the whole transport, so this is subtracted
/// before the remainder is given to the video encoder.
const AUDIO_BITRATE_BPS: u32 = 128_000;
const FALLBACK_AUDIO_BPS: u32 = 64_000;
pub(crate) const OPUS_PT: u8 = 111;

/// Each viewer starts Full. A shortfall at minimum video starts Timing.
/// Six continuous seconds allow Reduced. Headroom restores Full before
/// video rises. No terminal state; retiring the viewer drops its controller.
#[derive(Clone, Copy, Debug, PartialEq)]
enum AudioRate {
    Full,
    Timing(Instant),
    Reduced,
}
impl AudioRate {
    fn next(self, now: Instant, video: u32, estimate: u32) -> Self {
        let available = estimate.saturating_sub(VIDEO_MIN_KBPS * 1000);
        if video > VIDEO_MIN_KBPS || available >= AUDIO_BITRATE_BPS {
            return Self::Full;
        }
        if self == Self::Reduced {
            return self;
        }
        // Ignore small fluctuations just below the normal reserve.
        if available >= 112_000 {
            return Self::Full;
        }
        match self {
            Self::Timing(start) if now.duration_since(start).as_secs() >= 6 => Self::Reduced,
            Self::Full => Self::Timing(now),
            _ => self,
        }
    }
    fn bps(self) -> u32 {
        if self == Self::Reduced {
            FALLBACK_AUDIO_BPS
        } else {
            AUDIO_BITRATE_BPS
        }
    }
}

struct AudioBudget {
    encoder: gst::Element,
    state: Mutex<(AudioRate, u32)>,
}
impl AudioBudget {
    fn update(&self, now: Instant, video: u32, sample: Option<u32>) -> u32 {
        let mut state = self.state.lock().expect("audio budget");
        if let Some(estimate) = sample {
            state.1 = estimate;
        }
        let next = state.0.next(now, video, state.1);
        if next.bps() != state.0.bps() {
            self.encoder.set_property("bitrate", next.bps() as i32);
        }
        state.0 = next;
        next.bps() / 1000
    }
}

#[test]
fn audio_is_the_last_cut_and_first_restored() {
    use AudioRate::*;
    let t = Instant::now();
    let later = |s| t + std::time::Duration::from_secs(s);
    assert_eq!(Full.next(t, 601, 664000), Full);
    assert_eq!(Full.next(t, 600, 720000), Full);
    let wait = Full.next(t, 600, 664000);
    assert_eq!(wait, Timing(t));
    assert_eq!(wait.next(later(5), 600, 664000), wait);
    assert_eq!(wait.next(later(5), 600, 728000), Full);
    assert_eq!(wait.next(later(6), 600, 664000), Reduced);
    assert_eq!(Reduced.next(later(7), 600, 720000), Reduced);
    assert_eq!(Reduced.next(later(8), 600, 728000), Full);
    assert_eq!(Reduced.next(later(8), 601, 664000), Full);
}
/// The MediaStream id signalled for both tracks (the `msid` on each
/// `webrtcbin` sink pad). Left unset, the audio falls back to the RTP cname
/// and the video signals nothing until its ssrc is known, so a browser
/// viewer sees the tracks arrive in two unrelated streams. One shared id
/// groups them into a single remote MediaStream.
const MEDIA_STREAM_ID: &str = "clarity-share";
/// A floor that keeps screen content legible under mild congestion. The
/// estimator can still drop here, but not to the point where text is unreadable.
const VIDEO_MIN_KBPS: u32 = 600;
/// How many remote candidates one connection holds before its first answer
/// applies. A trickle is a handful per ICE generation; the bound only matters
/// when answers keep failing, and then the oldest candidates go first.
const MAX_QUEUED_CANDIDATES: usize = 64;

/// The starting video rate for an adaptive viewer. Deliberately high — near the
/// ceiling — because the Google congestion estimator cannot measure capacity
/// above the rate actually being sent. Screen content is often low-complexity,
/// so a low start makes the CBR encoder send little, the estimator reads that as
/// the link's ceiling, and the rate stays stuck low (the ~800 kbps trap).
/// Starting near the ceiling makes NVENC pad to a high rate, so the estimator
/// sees real throughput, confirms headroom, and only backs off on genuine
/// congestion. The first burst is capped so a very high ceiling does not flood a
/// constrained link on connect; the estimator ramps the rest of the way.
fn start_video_kbps(ceiling_kbps: u32) -> u32 {
    (ceiling_kbps * 3 / 4).clamp(VIDEO_MIN_KBPS, ceiling_kbps.min(6_000))
}

/// Sets an NVENC encoder's `max-bitrate` (the VBR peak) in kbit/sec, when the
/// element exposes the property. Older or software encoders that lack it keep
/// their single-rate behaviour.
fn set_max_bitrate(encoder: &gst::Element, kbps: u32) {
    if encoder.find_property("max-bitrate").is_some() {
        encoder.set_property("max-bitrate", kbps);
    }
}

/// A negotiable video codec, in the vocabulary rankings and settings use.
/// The presenter offers every ranked codec its installation can encode; the
/// viewer's answer picks the first it can decode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VideoCodecId {
    Av1,
    Vp9,
    Vp8,
}

impl VideoCodecId {
    /// Every codec the engine knows, in the default preference order:
    /// hardware first by quality per bit, software last.
    pub const ALL: [Self; 3] = [Self::Av1, Self::Vp9, Self::Vp8];

    /// The stable lowercase identifier settings persist.
    pub fn id(self) -> &'static str {
        match self {
            Self::Av1 => "av1",
            Self::Vp9 => "vp9",
            Self::Vp8 => "vp8",
        }
    }

    /// The display label, matching the RTP encoding name.
    pub fn label(self) -> &'static str {
        VideoCodec::from_id(self).encoding_name()
    }

    /// Parses a persisted identifier; case-insensitive.
    pub fn parse(id: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|codec| codec.id().eq_ignore_ascii_case(id.trim()))
    }
}

/// One row of [`video_codec_inventory`]: whether this installation can encode
/// the codec, and whether that encoder is hardware. Settings UIs rank from
/// this so the user sees what a choice costs.
#[derive(Debug, Clone, Copy)]
pub struct VideoCodecCapability {
    pub codec: VideoCodecId,
    pub hardware: bool,
    pub available: bool,
}

/// Probes the installed GStreamer elements for every codec the engine knows,
/// in default preference order.
pub fn video_codec_inventory() -> Vec<VideoCodecCapability> {
    let _ = crate::playback::ensure_gstreamer();
    VideoCodecId::ALL
        .into_iter()
        .map(|id| {
            let codec = VideoCodec::from_id(id);
            VideoCodecCapability {
                codec: id,
                hardware: codec.is_hardware(),
                available: codec.is_available(),
            }
        })
        .collect()
}

/// A part of GStreamer that sharing a screen needs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SharingPart {
    /// Captures displays and windows.
    Capture,
    /// Encodes the video and sends it.
    Encoder,
}

/// Why this computer can't share a screen, in a room or in a call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SharingGap {
    /// GStreamer does not start, for this reason.
    Runtime(String),
    /// This element of a part is not installed, or damaged.
    Missing(SharingPart, &'static str),
    /// A policy such as Smart App Control keeps every app from using it.
    Blocked(SharingPart, &'static str),
}

impl SharingGap {
    /// The part with this element does not load.
    fn at(element: &'static str) -> Self {
        let (part, file) = match element {
            #[cfg(windows)]
            HDR_SOURCE => (SharingPart::Capture, "gstd3d12.dll"),
            SCREEN_SOURCE => (SharingPart::Capture, "gstd3d11.dll"),
            // The desktop does not start without the other files, see
            // `check_desktop_runtime`.
            _ => (SharingPart::Encoder, "gstvpx.dll"),
        };
        match crate::runtime::is_blocked(element, file) {
            true => Self::Blocked(part, element),
            false => Self::Missing(part, element),
        }
    }
}

/// What keeps this computer from sharing a screen in a room, if anything
/// does. Loads everything that it takes, without capturing anything: not for
/// the UI thread. Ask again after a repair.
pub fn room_sharing_gap(video_codecs: &[VideoCodecId], tone_map: bool) -> Option<SharingGap> {
    if let Err(error) = crate::playback::ensure_gstreamer() {
        return Some(SharingGap::Runtime(error.to_string()));
    }
    let codec = VideoCodec::resolve_ranking(video_codecs)[0];
    let mut elements = broadcast_elements(screen_source(tone_map), codec);
    elements.find(|element| !loads(element)).map(SharingGap::at)
}

/// What keeps this computer from sharing a screen in a call, if anything does.
/// A desktop that does not allow it says so later, see
/// [`CaptureError::Unavailable`](crate::CaptureError::Unavailable).
///
/// Loading the parts can take a third of a second the first time: ask where
/// nobody waits. Ask again after a repair.
pub fn call_sharing_gap() -> Option<SharingGap> {
    match crate::playback::ensure_gstreamer() {
        Ok(()) => missing_in_call(loads).map(SharingGap::at),
        Err(error) => Some(SharingGap::Runtime(error.to_string())),
    }
}

/// Being listed is not enough, because GStreamer's list can be older than a
/// policy or a damaged file. An element is only there once it has loaded.
fn loads(element: &str) -> bool {
    gst::ElementFactory::find(element).is_some_and(|factory| factory.load().is_ok())
}

/// The first element that is missing for a call. Only asks about an encoder
/// when it needs that one.
fn missing_in_call(has: impl Fn(&str) -> bool) -> Option<&'static str> {
    let lacks = |codec: VideoCodec| {
        let mut parts = codec.required_elements().iter().copied();
        parts.find(|part| !has(part))
    };
    if !has(SCREEN_SOURCE) {
        return Some(SCREEN_SOURCE);
    }
    let software = lacks(VideoCodec::Vp8)?;
    lacks(VideoCodec::Av1Nvenc).map(|_| software)
}

fn screen_source(tone_map: bool) -> &'static str {
    #[cfg(windows)]
    if tone_map {
        return HDR_SOURCE;
    }
    let _ = tone_map;
    SCREEN_SOURCE
}

/// The elements a broadcast is built from, whoever watches.
fn broadcast_elements(
    source: &'static str,
    codec: VideoCodec,
) -> impl Iterator<Item = &'static str> {
    [
        source,
        "tee",
        "webrtcbin",
        "valve",
        "videoconvert",
        "videoscale",
    ]
    .into_iter()
    .chain(codec.required_elements().iter().copied())
}

/// The codec a viewer branch encodes with. Hardware NVENC holds a steady
/// bitrate without CPU cost, which the software encoders cannot at high
/// resolutions; VP8 is the mandatory-to-implement safety net every WebRTC
/// endpoint decodes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum VideoCodec {
    Av1Nvenc,
    Vp9,
    Vp8,
}

impl VideoCodec {
    /// Some drivers register an encoder even when the adapter cannot open it.
    /// Exercise the same encoder settings, browser profile and packetizer as a viewer.
    fn probe_av1(self) -> bool {
        let Ok((chain, _)) = self.build_encode(2_000, 96) else {
            return false;
        };
        let Ok(source) = gst::ElementFactory::make("videotestsrc")
            .property("num-buffers", 4i32)
            .build()
        else {
            return false;
        };
        let Ok(sink) = gst::ElementFactory::make("fakesink")
            .property("sync", false)
            .build()
        else {
            return false;
        };
        let pipeline = gst::Pipeline::new();
        let elements: Vec<_> = std::iter::once(source)
            .chain(chain)
            .chain([sink.clone()])
            .collect();
        if pipeline.add_many(&elements).is_err() || gst::Element::link_many(&elements).is_err() {
            return false;
        }
        let encoded = pipeline.set_state(gst::State::Playing).is_ok()
            && pipeline
                .bus()
                .unwrap()
                .timed_pop_filtered(
                    gst::ClockTime::from_seconds(4),
                    &[gst::MessageType::Error, gst::MessageType::Eos],
                )
                .is_some_and(|message| message.type_() == gst::MessageType::Eos)
            && sink
                .property::<Option<gst::Sample>>("last-sample")
                .is_some();
        let _ = pipeline.set_state(gst::State::Null);
        encoded
    }

    fn from_id(id: VideoCodecId) -> Self {
        match id {
            VideoCodecId::Av1 => Self::Av1Nvenc,
            VideoCodecId::Vp9 => Self::Vp9,
            VideoCodecId::Vp8 => Self::Vp8,
        }
    }

    /// Resolves the user's ranking (or the default order when empty) to the
    /// codecs this installation can actually encode, preserving rank. The
    /// result is what the offer advertises; it always contains at least VP8,
    /// the codec every WebRTC endpoint must decode.
    fn resolve_ranking(ranking: &[VideoCodecId]) -> Vec<Self> {
        let ranked: Vec<Self> = if ranking.is_empty() {
            VideoCodecId::ALL
                .iter()
                .map(|id| Self::from_id(*id))
                .collect()
        } else {
            ranking.iter().map(|id| Self::from_id(*id)).collect()
        };
        let mut available: Vec<Self> = ranked
            .into_iter()
            .filter(|codec| codec.is_available())
            .collect();
        if available.is_empty() {
            available.push(Self::Vp8);
        }
        available
    }

    fn is_available(self) -> bool {
        self.required_elements()
            .iter()
            .all(|name| gst::ElementFactory::find(name).is_some())
    }

    /// The RTP encoding name, doubling as the display name in stats.
    fn encoding_name(self) -> &'static str {
        match self {
            Self::Av1Nvenc => "AV1",
            Self::Vp9 => "VP9",
            Self::Vp8 => "VP8",
        }
    }

    /// The display name reported in per-viewer stats.
    fn label(self) -> &'static str {
        self.encoding_name()
    }

    fn required_elements(self) -> &'static [&'static str] {
        match self {
            Self::Av1Nvenc => &["nvav1enc", "av1parse", "rtpav1pay"],
            Self::Vp9 => &["vp9enc", "rtpvp9pay"],
            Self::Vp8 => &["vp8enc", "rtpvp8pay"],
        }
    }

    /// The raw pixel format the encoder consumes. The shared path normalizes
    /// to the top-ranked codec's format; a branch whose negotiated codec
    /// wants another format converts locally.
    fn raw_format(self) -> &'static str {
        match self {
            Self::Av1Nvenc => "NV12",
            Self::Vp9 | Self::Vp8 => "I420",
        }
    }

    fn is_hardware(self) -> bool {
        !matches!(self, Self::Vp8 | Self::Vp9)
    }

    /// Applies an average target and a peak (VBR cap), translating to each
    /// encoder's bitrate unit: NVENC's `bitrate`/`max-bitrate` are kbit/sec,
    /// vp8enc's `target-bitrate` is bit/sec (CBR, so the peak is unused).
    fn set_rate(self, encoder: &gst::Element, target_kbps: u32, max_kbps: u32) {
        if self.is_hardware() {
            encoder.set_property("bitrate", target_kbps);
            set_max_bitrate(encoder, max_kbps.max(target_kbps));
        } else {
            encoder.set_property(
                "target-bitrate",
                i32::try_from(target_kbps.saturating_mul(1000)).unwrap_or(i32::MAX),
            );
        }
    }

    /// The `application/x-rtp` structure advertising this codec at `pt`, as
    /// used both in the branch's capsfilter and in the transceiver's
    /// codec-preferences that make the offer multi-codec.
    fn rtp_structure(self, pt: u32) -> gst::Structure {
        let mut structure = gst::Structure::builder("application/x-rtp")
            .field("media", "video")
            .field("encoding-name", self.encoding_name())
            .field("clock-rate", 90_000)
            .field("payload", i32::try_from(pt).unwrap_or(96))
            .field("rtcp-fb-nack-pli", true);
        // The transport-wide congestion control extension carries the feedback
        // the GCC estimator consumes; without the local element the offer stays
        // honest and adaptation simply never engages.
        if gst::ElementFactory::find("rtphdrexttwcc").is_some() {
            structure = structure
                .field("rtcp-fb-transport-cc", true)
                .field("extmap-3", TWCC_EXTENSION_URI);
        }
        // The others say themselves which colors they have. An older viewer could
        // lose the first picture of AV1 over this.
        if self == Self::Vp8 && gst::ElementFactory::find(crate::colors::NOTE).is_some() {
            structure = structure.field("extmap-4", crate::colors::NOTE_URI);
        }
        structure.build()
    }

    /// Builds the encode-to-RTP chain (encoder … capsfilter) and returns it
    /// with the encoder element for live bitrate control. The per-viewer branch
    /// links queue → valve into the first element and the last into webrtcbin.
    fn build_encode(
        self,
        initial_kbps: u32,
        pt: u32,
    ) -> Result<(Vec<gst::Element>, gst::Element), String> {
        let make = |name: &str| {
            gst::ElementFactory::make(name)
                .build()
                .map_err(|_| format!("`{name}` is unavailable"))
        };
        // NVENC low-latency VBR: a static screen costs almost nothing and a busy
        // screen bursts up to `max-bitrate`, so idle bandwidth stays low the way
        // a browser sender's does. The adaptive controller drives both the
        // average and the peak. Identical across codecs.
        let configure_nvenc = |encoder: &gst::Element| {
            encoder.set_property_from_str("rc-mode", "vbr");
            encoder.set_property_from_str("tune", "low-latency");
            encoder.set_property("zerolatency", true);
            encoder.set_property("bframes", 0u32);
            // Quality per bit. The p6 preset spends more GPU on each frame
            // (hardware NVENC keeps that comfortably realtime at screen-share
            // resolutions), spatial AQ shifts bits toward the detailed
            // regions text lives in, and the quarter-resolution first pass
            // lets the second pass place bits where the frame needs them.
            // Guarded per property: older nvcodec builds lack some of these,
            // and the encoder works without them.
            if encoder.find_property("preset").is_some() {
                encoder.set_property_from_str("preset", "p6");
            }
            if encoder.find_property("spatial-aq").is_some() {
                encoder.set_property("spatial-aq", true);
            }
            if encoder.find_property("multi-pass").is_some() {
                encoder.set_property_from_str("multi-pass", "two-pass-quarter");
            }
            encoder.set_property("bitrate", initial_kbps);
            set_max_bitrate(encoder, initial_kbps);
        };
        // Realtime software encoding, shared by VP8 and VP9: deadline=1
        // selects realtime mode; PLI keyframes arrive as upstream
        // force-keyunit events.
        let configure_vpx = |encoder: &gst::Element| {
            encoder.set_property("deadline", 1i64);
            encoder.set_property_from_str("end-usage", "cbr");
            encoder.set_property(
                "target-bitrate",
                i32::try_from(initial_kbps.saturating_mul(1000)).unwrap_or(i32::MAX),
            );
            encoder.set_property("cpu-used", 8i32);
            encoder.set_property("threads", 4i32);
            // `vp9enc` looks 25 pictures ahead unless told otherwise: a
            // share almost a second late, and key frames just as late.
            encoder.set_property("lag-in-frames", 0i32);
        };
        let (encoder, middle): (gst::Element, Vec<gst::Element>) = match self {
            Self::Av1Nvenc => {
                let encoder = make("nvav1enc")?;
                configure_nvenc(&encoder);
                let parse = make("av1parse")?;
                let pay = make("rtpav1pay")?;
                pay.set_property("pt", pt);
                (encoder, vec![parse, pay])
            }
            Self::Vp9 => {
                let encoder = make("vp9enc")?;
                configure_vpx(&encoder);
                let pay = make("rtpvp9pay")?;
                pay.set_property("pt", pt);
                pay.set_property_from_str("picture-id-mode", "15-bit");
                (encoder, vec![pay])
            }
            Self::Vp8 => {
                let encoder = make("vp8enc")?;
                configure_vpx(&encoder);
                let pay = make("rtpvp8pay")?;
                pay.set_property("pt", pt);
                pay.set_property_from_str("picture-id-mode", "15-bit");
                (encoder, vec![pay])
            }
        };
        let caps = gst::ElementFactory::make("capsfilter")
            .property("caps", {
                let mut caps = gst::Caps::new_empty();
                caps.get_mut()
                    .expect("caps are not yet shared")
                    .append_structure(self.rtp_structure(pt));
                caps
            })
            .build()
            .map_err(|_| "`capsfilter` is unavailable".to_owned())?;
        let mut chain = vec![encoder.clone()];
        chain.extend(middle);
        chain.push(caps);
        Ok((chain, encoder))
    }
}

/// Confirm NVENC can produce AV1 RTP before advertising it to the group.
pub(super) fn group_av1_available() -> bool {
    let codec = VideoCodec::from_id(VideoCodecId::Av1);
    if !codec.is_available() {
        return false;
    }
    static PROBED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *PROBED.get_or_init(|| codec.probe_av1())
}

/// Change what a group share's encoder aims for while it runs.
pub(super) fn set_group_rate(codec: VideoCodecId, encoder: &gst::Element, kbps: u32) {
    VideoCodec::from_id(codec).set_rate(encoder, kbps, kbps);
}

/// The encoder is named `encoder`, for [`set_group_rate`].
pub(super) fn group_av1(kbps: u32) -> Option<Vec<gst::Element>> {
    let (chain, encoder) = VideoCodec::from_id(VideoCodecId::Av1)
        .build_encode(kbps, 102)
        .ok()?;
    encoder.set_property("name", "encoder");
    if encoder
        .find_property("gop-size")
        .is_some_and(|p| p.value_type() == i32::static_type())
    {
        encoder.set_property("gop-size", 60i32);
    }
    chain.last()?.set_property(
        "caps",
        gst::Caps::builder("application/x-rtp")
            .field("media", "video")
            .field("encoding-name", "AV1")
            .field("clock-rate", 90000i32)
            .field("payload", 102i32)
            .build(),
    );
    Some(chain)
}

/// A locally generated test pattern with a burned-in timestamp; everything
/// downstream of the source is identical to a real capture.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SyntheticSource {
    pub width: u32,
    pub height: u32,
    pub frame_rate: u32,
}

#[derive(Debug)]
pub enum SourceConfig {
    Synthetic(SyntheticSource),
    /// A negotiated screen or window capture. Windows reports loss of this
    /// source separately so the presenter can park it and keep the room open.
    Screen(CaptureStream),
    /// The internal placeholder shown while nothing is shared: black frames
    /// at a token rate, encoding to near-zero bitrate. No capture grant
    /// exists while this source is active, so a broadcast can open before the
    /// presenter shares and stay alive between shares.
    Idle,
    /// Any of them, with small pictures of it for the person who shares.
    Previewed(Box<SourceConfig>, FrameSink),
}

impl SourceConfig {
    /// The element that captures it.
    pub(crate) fn element(&self) -> &'static str {
        match self {
            Self::Synthetic(_) | Self::Idle => "videotestsrc",
            #[cfg(windows)]
            Self::Screen(stream) => screen_source(stream.tone_map),
            #[cfg(not(windows))]
            Self::Screen(_) => screen_source(false),
            Self::Previewed(source, _) => source.element(),
        }
    }
}

/// What sound accompanies the picture. Audio that cannot be captured
/// downgrades to a video-only broadcast rather than failing.
#[derive(Debug, Clone)]
pub enum AudioCapture {
    Disabled,
    /// Everything the presenter hears — the default output's monitor for a
    /// real capture (WASAPI loopback on Windows), a soft test tone for the
    /// synthetic source, and silence while idle. The head follows the video source across swaps, so a
    /// broadcast opened idle picks up the real monitor when sharing starts.
    SystemMix,
    /// Capture and mix specific playback streams, each a PipeWire target
    /// object (object serial or node name) on Linux, or a process id on
    /// Windows (process loopback of that process tree). One target shares a single
    /// application; several express a system mix with some applications
    /// excluded — the caller assembles the set. Targets are a snapshot at
    /// start: streams appearing later are not added, and every listed stream
    /// must exist or the audio downgrades to video-only.
    Streams {
        targets: Vec<String>,
    },
}

pub struct BroadcastConfig {
    pub source: SourceConfig,
    pub audio: AudioCapture,
    /// The ranked codecs the offer advertises, best first; an empty ranking
    /// means the default order ([`VideoCodecId::ALL`]). Codecs whose encoder
    /// is not installed are skipped; VP8 backstops an empty result.
    pub video_codecs: Vec<VideoCodecId>,
    /// The maximum frame rate, in frames per second. Frames above this are
    /// dropped ahead of the tee; a slower source is passed through unchanged.
    pub frame_rate: u32,
    pub ice: IceConfiguration,
    pub force_relay: bool,
    /// A local self-preview of the captured screen, delivered as RGBA. `Some`
    /// taps the video tee into a leaky appsink so the presenter can see what
    /// they are sharing; a slow UI never backpressures the broadcast.
    pub preview_frames: Option<FrameSink>,
    /// The largest frame (width, height) fed to the encoders; a bigger
    /// capture is scaled down preserving aspect. `None` keeps the 2560x1440
    /// default, the web client's capture ceiling.
    pub capture_ceiling: Option<(u32, u32)>,
}

/// Per-viewer encoding policy. `bitrate_kbps` is the ceiling; with `adaptive`
/// set, transport feedback from this viewer steers the actual rate between a
/// safety floor and that ceiling, the way browsers adapt senders. Without it
/// the encoder holds the ceiling, subject only to
/// [`Broadcast::set_bitrate`].
#[derive(Debug, Clone, Copy)]
pub struct EncoderSettings {
    pub bitrate_kbps: u32,
    pub adaptive: bool,
}

/// A snapshot of the installed audio head and its pre-Opus stereo RMS level.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OutgoingAudio {
    Off,
    Unavailable(String),
    System {
        dbfs: i16,
    },
    TestTone {
        dbfs: i16,
    },
    Applications {
        sources: Vec<String>,
        missing: usize,
        dbfs: i16,
    },
}

impl OutgoingAudio {
    pub fn dbfs(&self) -> Option<i16> {
        match self {
            Self::System { dbfs } | Self::TestTone { dbfs } | Self::Applications { dbfs, .. } => {
                Some(*dbfs)
            }
            Self::Off | Self::Unavailable(_) => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum BroadcastEvent {
    Stage {
        peer_id: String,
        signal: clarity_protocol::StageSignal,
    },
    /// An SDP offer to relay to this viewer, including renegotiations.
    Offer {
        peer_id: String,
        sdp: String,
        ice_restart: bool,
    },
    IceCandidate {
        peer_id: String,
        candidate: String,
        sdp_m_line_index: u32,
    },
    ViewerConnection {
        peer_id: String,
        state: ConnectionState,
    },
    ViewerStats {
        peer_id: String,
        stats: SenderStats,
    },
    /// A chat message arrived from a viewer over its data channel. The
    /// broadcast relays it to the other viewers itself; this reports it so the
    /// presenter can display it.
    Chat {
        peer_id: String,
        text: String,
    },
    /// One capture head ended. Only its owner may park it, after checking the
    /// element identity: a replacement can already be sending to these peers.
    CaptureLost {
        source_id: String,
        message: &'static str,
    },
    /// The broadcast stopped and will not recover: the source or pipeline
    /// failed. Individual viewer failures do not end the broadcast.
    Ended {
        reason: String,
    },
}

#[derive(Debug, thiserror::Error)]
pub enum BroadcastError {
    #[error("the media runtime could not be initialized: {0}")]
    Init(String),
    #[error(
        "the media component `{0}` is unavailable; install the GStreamer base, good, and bad plugin sets"
    )]
    MissingComponent(&'static str),
    #[error("the broadcast pipeline could not be started: {0}")]
    Start(String),
    #[error("the viewer connection could not be created: {0}")]
    Viewer(String),
    #[error("the viewer answer contained SDP the media stack could not parse")]
    InvalidSdp,
}

/// Sends one video source to any number of viewers, each on an independent
/// connection with its own encoder, so per-viewer quality never couples
/// viewers to each other.
///
/// The broadcast is the offerer: adding a viewer produces an `Offer` event,
/// and [`accept_answer`](Self::accept_answer) completes that negotiation.
/// Remote candidates are accepted in any order relative to the answer. Viewer
/// ids are caller-chosen; operations on unknown or already-removed viewers are
/// ignored, so admission races resolve harmlessly. [`pause`](Self::pause)
/// stops media flow to every viewer while keeping their connections
/// negotiated. The source can be swapped mid-broadcast
/// ([`replace_source`](Self::replace_source)) or parked entirely
/// ([`idle`](Self::idle)) without touching any viewer connection. Parking
/// clears a pause; a new source keeps it, so a paused share stays dark until
/// [`resume`](Self::resume) (see [`Share`]).
pub struct Broadcast {
    pipeline: gst::Pipeline,
    tee: gst::Element,
    /// Present when the broadcast carries audio.
    audio_tee: Option<gst::Element>,
    shared: Arc<Shared>,
    shutdown: Arc<AtomicBool>,
    bus_thread: Option<JoinHandle<()>>,
    /// The replaceable capture-side elements, from the source up to (not
    /// including) the fixed normalization tail.
    source_head: Mutex<Vec<gst::Element>>,
    /// First element of the fixed normalization tail (`videoconvert`); a
    /// replacement source head links into it.
    tail: gst::Element,
    /// The pinned-size capsfilter ending the tail, re-pinned from each
    /// source's caps notify.
    normalize: gst::Element,
    /// The configured capture ceiling `fit_within_capture_ceiling` scales
    /// oversized sources into, re-applied when the source is replaced.
    capture_ceiling: (i64, i64),
    /// The profile's frame rate, pinned into the normalize caps so the
    /// stream is constant-rate into the encoder; re-applied on source swaps.
    frame_rate: i32,
    /// The live capture backing the current source; dropping it revokes the
    /// compositor stream, so it is swapped together with the source head and
    /// released entirely while idle.
    capture: Mutex<Option<CaptureStream>>,
    /// First element of the fixed audio tail (`audioconvert`); a replacement
    /// audio head links into it. `None` when the broadcast has no audio. The
    /// head itself is [`Shared::audio`].
    audio_tail_input: Option<gst::Element>,
    /// What the audio head captures when a source is live, rebuilt on every
    /// source swap.
    audio_config: AudioCapture,
    /// What the shared source is doing, which decides every valve; see
    /// [`Share`]. Lock order: taken before `Shared::viewers`.
    share: Mutex<Share>,
    /// Only while something is shared. The idle placeholder can wait.
    on_time: Mutex<Option<OnTime>>,
}

/// Which audio head accompanies the current video source. The idle
/// placeholder is always silence and holds no capture of any kind; the
/// synthetic source keeps its soft test tone for `SystemMix` so the audio
/// path stays audible in development.
#[derive(Clone, Copy, PartialEq, Eq)]
enum AudioHeadMode {
    Capture,
    Synthetic,
    Idle,
}

impl AudioHeadMode {
    fn of(source: &SourceConfig) -> Self {
        match source {
            SourceConfig::Screen(_) => Self::Capture,
            SourceConfig::Synthetic(_) => Self::Synthetic,
            SourceConfig::Idle => Self::Idle,
            SourceConfig::Previewed(source, _) => Self::of(source),
        }
    }
}

struct Shared {
    events: mpsc::UnboundedSender<BroadcastEvent>,
    viewers: Mutex<HashMap<String, ViewerEntry>>,
    /// Server-known display names by peer id. Chat relayed from a viewer is
    /// stamped with this name, never with the sender the payload claims.
    display_names: Mutex<HashMap<String, String>>,
    ice: Mutex<IceEndpoints>,
    /// The offered codec ranking; index `i` is advertised at payload type
    /// `96 + i`. The top entry is the branch built before negotiation and
    /// defines the shared normalize format.
    codecs: Vec<VideoCodec>,
    /// What the presenter allows every viewer, now and later.
    video_limit: SharedLimit,
    force_relay: bool,
    ended: AtomicBool,
    /// The replaceable audio head and the stream targets it mixes; see
    /// [`AudioHead`]. One lock for both, so a source swap and a reconcile can
    /// never interleave, and the bus watch attributes audio errors against
    /// the same state.
    audio: Mutex<AudioState>,
    level: Arc<Mutex<Option<(Instant, i16)>>>,
    /// Elements that have left, or are leaving, the pipeline: the branches
    /// of viewers whose teardown is in flight, and whatever a failed install,
    /// a codec swap, or an audio head swap discarded. A collapsing connection
    /// keeps posting errors between its removal from `viewers` and the branch
    /// leaving the pipeline, and a discarded element's error can still sit in
    /// the bus queue; tracking them here keeps those stragglers attributable
    /// so they cannot end the share.
    dismantling: Mutex<Vec<gst::Element>>,
}

/// One connection's lifetime under a viewer id.
///
/// The caller-chosen id cannot tell connections apart: a rebuild removes a
/// viewer and adds the same id back while the retired `webrtcbin` lives on
/// for up to five seconds in `settle_ice_gathering`, still firing callbacks.
/// Every closure wired to a connection captures that connection's
/// incarnation, so a late candidate, connection state, offer, answer, chat
/// message, or stats reply from a retired connection is recognisably stale
/// and dropped instead of landing on its successor.
///
/// ```text
/// Live --removed (remove_viewer, bus containment, failed build)--> Retired
/// ```
///
/// `Retired` is terminal. Invariants: a retired incarnation emits no event
/// and creates no offer; its offer pacing, candidate queue, and stats
/// baseline belong to it alone and never carry over to a rebuilt
/// connection. Nothing here touches GStreamer or the viewer map, so signal
/// handlers consult it without taking the viewers lock.
struct Incarnation {
    peer_id: String,
    retired: AtomicBool,
    pacing: Mutex<OfferPacing>,
    candidates: Mutex<CandidateQueue>,
    stats_baseline: Mutex<Option<StatsBaseline>>,
}

impl Incarnation {
    fn new(peer_id: &str) -> Arc<Self> {
        Arc::new(Self {
            peer_id: peer_id.to_owned(),
            retired: AtomicBool::new(false),
            pacing: Mutex::new(OfferPacing::Stable),
            candidates: Mutex::new(CandidateQueue::default()),
            stats_baseline: Mutex::new(None),
        })
    }

    fn is_live(&self) -> bool {
        !self.retired.load(Ordering::SeqCst)
    }

    fn retire(&self) {
        if !self.retired.swap(true, Ordering::SeqCst) {
            tracing::debug!(
                peer = %self.peer_id,
                from = "live",
                to = "retired",
                "viewer connection"
            );
        }
    }

    /// Reports `event` on this connection's behalf; a retired connection's
    /// events are dropped. `true` when the event was sent.
    fn emit(&self, events: &mpsc::UnboundedSender<BroadcastEvent>, event: BroadcastEvent) -> bool {
        self.is_live() && events.send(event).is_ok()
    }

    /// Whether to create an offer now (see [`OfferPacing::on_request`]);
    /// never for a retired connection.
    fn request_offer(&self, ice_restart: bool) -> bool {
        self.is_live() && self.pace(|pacing| pacing.on_request(ice_restart)) == OfferRequest::Create
    }

    fn offer_failed(&self) {
        self.pace(OfferPacing::on_offer_failed);
    }

    fn answer_arrived(&self, reuses_ice_credentials: bool) -> AnswerVerdict {
        self.pace(|pacing| pacing.on_answer(reuses_ice_credentials))
    }

    /// Closes the round an answer settled; `true` when a folded follow-up
    /// should run now.
    fn answer_settled(&self) -> bool {
        self.pace(OfferPacing::on_settled) && self.is_live()
    }

    fn pace<R>(&self, transition: impl FnOnce(&mut OfferPacing) -> R) -> R {
        let mut pacing = self.pacing.lock().expect("offer pacing lock");
        let from = *pacing;
        let result = transition(&mut pacing);
        if *pacing != from {
            tracing::debug!(peer = %self.peer_id, ?from, to = ?*pacing, "offer pacing");
        }
        result
    }

    /// Queues a remote candidate, or hands it back to apply now once an
    /// answer has applied.
    fn accept_candidate(&self, mline: u32, candidate: &str) -> Option<(u32, String)> {
        self.candidates
            .lock()
            .expect("candidate lock")
            .accept(mline, candidate.to_owned())
    }

    /// Marks the remote description applied and hands back what queued.
    fn remote_description_applied(&self) -> Vec<(u32, String)> {
        self.candidates.lock().expect("candidate lock").drain()
    }
}

/// Offer/answer pacing for one connection: at most one ordinary offer awaits
/// its answer.
///
/// Renegotiation is requested from several places — the explicit initial
/// offer, webrtcbin's `on-negotiation-needed`, the re-offer once the
/// negotiated video branch has caps — and they can land close together. A
/// late source (WASAPI loopback, say) delivers its caps after the initial
/// offer is created but before it is installed as the local description, and
/// webrtcbin then asks for another offer. Two offers in flight leave the
/// viewer answering the wrong one and the connection never forms. Requests
/// made while an offer is outstanding fold into one follow-up round once its
/// answer settles; that offer reflects everything requested meanwhile.
///
/// An ICE restart is never held back — recovery cannot wait on an answer that
/// may never come — so it supersedes the outstanding offer, whose answer
/// still arrives first: signaling is ordered and a viewer answers each offer
/// in turn. Answers name no offer, so one is dropped as superseded only when
/// both signs agree: a restart is outstanding over a superseded offer, and
/// the answer reuses the ICE credentials already applied. A browser always
/// answers a restart with fresh credentials, so its restart answer is never
/// mistaken, even when it coalesced both offers into one answer; webrtcbin
/// keeps its credentials, so for a native viewer the order alone decides.
/// Every other answer is applied and closes the round. Two restarts in flight
/// are not told apart: the first answer applies against the newest offer, as
/// it always has.
///
/// ```text
/// Stable   --request-->                           Awaiting{restart?}               create
/// Awaiting --plain request-->                     Awaiting{again}                  fold
/// Awaiting --restart request-->                   Awaiting{restart, superseded+1}  create
/// Awaiting{superseded: 0} --offer failed-->       Stable
/// Awaiting{superseded: n} --offer failed-->       Awaiting{superseded: n-1}  (the older offer is out again)
/// Awaiting{restart, superseded > 0}
///          --answer reusing ICE credentials-->    Awaiting{superseded-1}           drop
/// Awaiting --answer settles (applied, rejected, unreadable)--> Stable   follow-up if again
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OfferPacing {
    /// No offer awaits an answer.
    Stable,
    /// The newest offer awaits its answer.
    Awaiting {
        /// Negotiation was requested meanwhile; one follow-up round runs
        /// once this offer settles.
        again: bool,
        /// The newest offer restarts ICE.
        restart: bool,
        /// Older offers it replaced whose answers may still arrive.
        superseded: u32,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OfferRequest {
    Create,
    Fold,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AnswerVerdict {
    Apply,
    /// The answer is for an offer an ICE restart replaced; applying it would
    /// pair the restart offer with stale credentials and fail the restart's
    /// own answer.
    Superseded,
}

impl OfferPacing {
    fn on_request(&mut self, ice_restart: bool) -> OfferRequest {
        match *self {
            Self::Stable => {
                *self = Self::Awaiting {
                    again: false,
                    restart: ice_restart,
                    superseded: 0,
                };
                OfferRequest::Create
            }
            // The restart offer reflects everything requested so far.
            Self::Awaiting { superseded, .. } if ice_restart => {
                *self = Self::Awaiting {
                    again: false,
                    restart: true,
                    superseded: superseded.saturating_add(1),
                };
                OfferRequest::Create
            }
            Self::Awaiting {
                restart,
                superseded,
                ..
            } => {
                *self = Self::Awaiting {
                    again: true,
                    restart,
                    superseded,
                };
                OfferRequest::Fold
            }
        }
    }

    /// No offer went out, so nothing will answer it. When it superseded an
    /// older offer, that one is outstanding again; whether it restarted is not
    /// tracked, so no answer is dropped against it.
    fn on_offer_failed(&mut self) {
        *self = match *self {
            Self::Awaiting {
                again, superseded, ..
            } if superseded > 0 => Self::Awaiting {
                again,
                restart: false,
                superseded: superseded - 1,
            },
            _ => Self::Stable,
        };
    }

    fn on_answer(&mut self, reuses_ice_credentials: bool) -> AnswerVerdict {
        match *self {
            Self::Awaiting {
                again,
                restart: true,
                superseded,
            } if superseded > 0 && reuses_ice_credentials => {
                *self = Self::Awaiting {
                    again,
                    restart: true,
                    superseded: superseded - 1,
                };
                AnswerVerdict::Superseded
            }
            _ => AnswerVerdict::Apply,
        }
    }

    fn on_settled(&mut self) -> bool {
        let again = matches!(*self, Self::Awaiting { again: true, .. });
        *self = Self::Stable;
        again
    }
}

/// Remote candidates for either end of a connection, held until SDP applies.
///
/// ```text
/// Queuing --description applied--> Direct   (the queue drains; later candidates go straight in)
/// ```
///
/// Bounded at [`MAX_QUEUED_CANDIDATES`]; past it the oldest go first, since
/// newer candidates belong to the latest ICE generation.
#[derive(Debug, PartialEq)]
pub(crate) enum CandidateQueue {
    Queuing(VecDeque<(u32, String)>),
    Direct,
}

impl Default for CandidateQueue {
    fn default() -> Self {
        Self::Queuing(VecDeque::new())
    }
}

impl CandidateQueue {
    pub(crate) fn accept(&mut self, mline: u32, candidate: String) -> Option<(u32, String)> {
        match self {
            Self::Direct => Some((mline, candidate)),
            Self::Queuing(queue) => {
                if queue.len() >= MAX_QUEUED_CANDIDATES {
                    queue.pop_front();
                }
                queue.push_back((mline, candidate));
                None
            }
        }
    }

    pub(crate) fn drain(&mut self) -> Vec<(u32, String)> {
        match std::mem::replace(self, Self::Direct) {
            Self::Queuing(queue) => queue.into(),
            Self::Direct => Vec::new(),
        }
    }
}

/// What the shared source is doing, as every viewer's valves see it.
///
/// ```text
/// Idle          --new source-->     Live
/// Live          --new source-->     Live
/// Paused        --new source-->     Paused  (the new source stays dark until resumed)
/// Live          --pause-->          Paused
/// Paused        --resume-->         Live
/// Live | Paused --idled-->          Idle    (the placeholder always flows)
/// Idle          --pause | resume--> Idle    (nothing to pause)
/// ```
///
/// Invariant: a committed valve, video or audio, drops exactly while the
/// share is `Paused`. The state has its own lock, taken before
/// `Shared::viewers`, and a valve is only ever committed (a viewer added, a
/// video branch attached) or refreshed with both held, so a pause can never
/// miss a valve being installed. A pause survives a source swap, so no frame
/// of a newly picked window reaches viewers while the presenter is paused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Share {
    Idle,
    Live,
    Paused,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ShareEvent {
    Pause,
    Resume,
    Idled,
    /// A real capture (screen or synthetic) replaced the source.
    NewSource,
}

impl Share {
    fn of(source: &SourceConfig) -> Self {
        match source {
            SourceConfig::Idle => Self::Idle,
            SourceConfig::Synthetic(_) | SourceConfig::Screen(_) => Self::Live,
            SourceConfig::Previewed(source, _) => Self::of(source),
        }
    }

    fn on(self, event: ShareEvent) -> Self {
        match (self, event) {
            (_, ShareEvent::Idled) => Self::Idle,
            (Self::Paused, ShareEvent::NewSource) => Self::Paused,
            (_, ShareEvent::NewSource) => Self::Live,
            (Self::Live, ShareEvent::Pause) => Self::Paused,
            (Self::Paused, ShareEvent::Resume) => Self::Live,
            (state, ShareEvent::Pause | ShareEvent::Resume) => state,
        }
    }

    /// Whether the valves drop media.
    fn drops(self) -> bool {
        self == Self::Paused
    }
}

/// The audio path's replaceable head and the per-application targets it
/// mixes.
struct AudioState {
    /// Set only by source selection. Recovery must never turn idle into capture.
    mode: AudioHeadMode,
    /// The presenter keeps the sound of every source back, see [`Broadcast::hold_audio`].
    held: bool,
    /// The most recently requested stream targets, applied on every rebuild
    /// so a swap back from idle resumes the current mix, not the one from
    /// start.
    targets: Vec<String>,
    head: AudioHead,
}

impl AudioState {
    /// What to build the head for. Held back, nothing is captured, as while idle.
    fn wanted(&self) -> AudioHeadMode {
        match self.held {
            true => AudioHeadMode::Idle,
            false => self.mode,
        }
    }
}

/// What feeds the fixed audio tail.
///
/// ```text
/// Absent                                          (no audio path; terminal)
/// Plain | Mix | Degraded --source swap, hold-->   Plain{kind} | Mix | Degraded
/// Plain | Mix            --capture error-->       Degraded{reason, retry_at}
/// Degraded with tail     --live retry due-->      Plain | Mix | Degraded
/// Only the current head can request a retry. A swap cancels the deadline.
/// Mix                    --set_audio_streams-->   Mix              (legs reconciled)
/// Mix                    --a leg's error-->       Mix              (that leg falls silent)
/// ```
///
/// A swap builds the head the new source asks for and records what it
/// actually installed: when that fails it falls back to silence
/// (`Plain { kind: Silence }`), and to `Degraded` if even silence cannot be
/// built. Audio downgrades; it never ends the broadcast. Invariants: every
/// element the head owns is attributable for bus errors (a leg's error drops
/// that leg, any other head error degrades the head), and every element it
/// discards moves to `dismantling`.
enum AudioHead {
    Absent,
    /// One source element: the monitor capture, the development tone, or
    /// silence.
    Plain {
        source: gst::Element,
        kind: PlainAudio,
    },
    Mix(AudioMixState),
    /// Failed elements stay attributable until the next rebuild.
    Degraded {
        retry_at: Instant,
        reason: String,
        remains: Vec<gst::Element>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PlainAudio {
    Monitor,
    Tone,
    Silence,
}

/// Which part of the audio head an error came from.
#[derive(Debug, PartialEq, Eq)]
enum AudioFault {
    /// One application leg of the mix, by its target.
    Leg(String),
    /// The head as a whole: the capture source, or the mix's skeleton.
    Head,
}

impl AudioHead {
    fn degraded(reason: String, remains: Vec<gst::Element>) -> Self {
        Self::Degraded {
            reason,
            remains,
            retry_at: Instant::now() + Duration::from_secs(10),
        }
    }

    fn retry_due(&self, now: Instant) -> bool {
        matches!(self, Self::Degraded { retry_at, .. } if now >= *retry_at)
    }

    /// Every element the head owns, output last.
    fn elements(&self) -> Vec<gst::Element> {
        match self {
            Self::Absent => Vec::new(),
            Self::Plain { source, .. } => vec![source.clone()],
            Self::Mix(mix) => {
                let mut elements = mix.skeleton.clone();
                elements.extend(mix.legs.values().flatten().cloned());
                elements.push(mix.mixer.clone());
                elements
            }
            Self::Degraded { remains, .. } => remains.clone(),
        }
    }

    fn fault(&self, element: &gst::Element) -> Option<AudioFault> {
        match self {
            Self::Absent => None,
            Self::Plain { source, .. } => (source == element).then_some(AudioFault::Head),
            Self::Mix(mix) => mix
                .legs
                .iter()
                .find_map(|(target, leg)| {
                    leg.contains(element)
                        .then(|| AudioFault::Leg(target.clone()))
                })
                .or_else(|| {
                    (mix.mixer == *element || mix.skeleton.contains(element))
                        .then_some(AudioFault::Head)
                }),
            Self::Degraded { remains, .. } => remains.contains(element).then_some(AudioFault::Head),
        }
    }

    fn label(&self) -> &'static str {
        match self {
            Self::Absent => "absent",
            Self::Plain {
                kind: PlainAudio::Monitor,
                ..
            } => "monitor",
            Self::Plain {
                kind: PlainAudio::Tone,
                ..
            } => "tone",
            Self::Plain {
                kind: PlainAudio::Silence,
                ..
            } => "silence",
            Self::Mix(_) => "mix",
            Self::Degraded { .. } => "degraded",
        }
    }
}

impl Shared {
    /// The top-ranked offered codec: the branch built ahead of negotiation,
    /// and the format the shared normalize path produces.
    fn top_codec(&self) -> VideoCodec {
        self.codecs[0]
    }
}

struct ViewerEntry {
    rotation: Arc<Mutex<RelayRotation>>,
    /// Which connection this entry is; see [`Incarnation`].
    incarnation: Arc<Incarnation>,
    webrtc: gst::Element,
    audio_valve: Option<gst::Element>,
    audio_budget: Option<Arc<AudioBudget>>,
    /// Every element this connection owns: its `webrtcbin`, its audio leg,
    /// and its video branch from the moment an install starts. The bus watch
    /// attributes errors by this list, and teardown dismantles it.
    branch: Vec<gst::Element>,
    audio_tee_pad: Option<gst::Pad>,
    /// The video encoder's current target in kbps — the estimator's decision
    /// when adaptive, or the fixed ceiling. Written from the estimator
    /// callback and read by the stats reporter, so it is lock-free.
    target_kbps: Arc<AtomicU32>,
    /// Total video RTP bytes handed to the connection, counted by a pad probe
    /// on the video sink pad. The adaptive controller derives its send-rate
    /// reading from this at the estimator's cadence; the 2-second stats poll
    /// is far too stale to classify the application-limited region around
    /// busy/static transitions.
    video_bytes_sent: Arc<AtomicU64>,
    video: VideoBranch,
    /// What live rate control drives: the attached branch's codec and
    /// encoder, mirrored here for the GCC callback (which never takes the
    /// viewers lock) and written in the same lock scope as `video`.
    rate_target: RateTarget,
    /// Chat with this viewer.
    chat: Chat,
}

impl ViewerEntry {
    fn set_valves(&self, drops: bool) {
        if let VideoBranch::Attached(attached) = &self.video {
            attached.valve.set_property("drop", drops);
        }
        if let Some(audio_valve) = &self.audio_valve {
            audio_valve.set_property("drop", drops);
            if let Some(budget) = &self.audio_budget {
                // A pause cannot count toward sustained congestion.
                budget.update(Instant::now(), VIDEO_MIN_KBPS, Some(u32::MAX));
            }
        }
    }
}

/// The entry `incarnation` was added as, while it is still that connection.
fn entry_of<'a>(
    viewers: &'a mut HashMap<String, ViewerEntry>,
    incarnation: &Arc<Incarnation>,
) -> Option<&'a mut ViewerEntry> {
    viewers
        .get_mut(&incarnation.peer_id)
        .filter(|entry| Arc::ptr_eq(&entry.incarnation, incarnation))
}

/// A viewer's video branch: the encode chain the answer's codec pick hangs
/// between the source tee and the connection's declared video m-line. No
/// encoder exists before the pick is known.
///
/// ```text
/// Pending | Unavailable --codec picked, install succeeds-->   Attached{codec}
/// Pending | Unavailable --no codec picked, or install fails--> Unavailable{reason}
/// Attached{a}           --b picked, swap succeeds-->          Attached{b}
/// Attached{a}           --b picked, encoder unbuildable-->    Attached{a}    (nothing touched)
/// Attached{a}           --b picked, swap fails-->             Unavailable{reason}  (branch detached)
/// ```
///
/// Invariants: an install registers its elements in the entry's `branch`
/// (error attribution) before any of them joins the pipeline, and taps the
/// tee last, in the lock scope that commits `Attached` and sets the valve
/// against the [`Share`], so no element the bus cannot attribute ever
/// carries media and a pause cannot miss the new valve. A failed install
/// takes one rollback path, [`Broadcast::abandon_video`], which leaves no
/// element in the pipeline and keeps the connection's video pad, unlinked,
/// for the next attach to reuse: releasing it would make webrtcbin
/// renegotiate, and a failure that persists would then loop through offer,
/// answer, and retry. Only `Attached` reports a codec.
enum VideoBranch {
    /// No answer has picked a codec yet.
    Pending,
    Attached(AttachedVideo),
    /// The viewer gets audio and chat only; a later answer may still attach.
    Unavailable {
        reason: String,
        /// The connection's video pad, once an install has requested it.
        sink_pad: Option<gst::Pad>,
    },
}

#[derive(Clone)]
struct AttachedVideo {
    codec: VideoCodec,
    queue: gst::Element,
    valve: gst::Element,
    /// The encode chain (encoder … capsfilter) between the valve and the
    /// connection; replaced in place by a codec swap.
    encode: Vec<gst::Element>,
    tee_pad: gst::Pad,
    /// The connection's video sink pad; it outlives codec swaps.
    sink_pad: gst::Pad,
}

impl VideoBranch {
    /// The connection's video pad an earlier install left for reuse.
    fn kept_sink_pad(&self) -> Option<gst::Pad> {
        match self {
            Self::Unavailable { sink_pad, .. } => sink_pad.clone(),
            Self::Pending | Self::Attached(_) => None,
        }
    }

    /// The codec actually encoding, if any.
    fn codec(&self) -> Option<VideoCodec> {
        match self {
            Self::Attached(attached) => Some(attached.codec),
            Self::Pending | Self::Unavailable { .. } => None,
        }
    }

    fn label(&self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Attached(_) => "attached",
            Self::Unavailable { .. } => "unavailable",
        }
    }
}

/// Whatever part of a video branch an install got as far as creating, for
/// [`Broadcast::abandon_video`].
struct VideoParts {
    elements: Vec<gst::Element>,
    tee_pad: Option<gst::Pad>,
    sink_pad: Option<gst::Pad>,
}

/// Why a video install is being rolled back.
enum Abandoned {
    /// The viewer left (or another install won) meanwhile; the branch state
    /// is not this install's to change.
    Silently,
    /// The install failed; the viewer gets no video until a later answer.
    Failed(String),
}

/// The encoder live rate control drives, and the codec whose property scheme
/// applies. `None` until the answer's codec pick attaches the encode chain;
/// swapped together with it.
type RateTarget = Arc<Mutex<VideoRate>>;

/// One connection starts unrestricted. A viewer can request a video-only
/// ceiling, or remove it, and so can the presenter for every viewer. The
/// stricter of the two counts. Neither changes the congestion estimate.
/// Codec changes retain the limits. Retirement drops the entire budget.
/// Packets that are sent again are part of the rate that is left.
struct VideoRate {
    encoder: Option<ActiveEncoder>,
    requested: (u32, u32),
    /// What this viewer asked for.
    limit: VideoLimit,
    /// What the presenter asked for.
    shared: SharedLimit,
    again: Arc<Again>,
}

type SharedLimit = Arc<Mutex<VideoLimit>>;

/// The most video that a reduced connection carries, in kbps.
pub const REDUCED_VIDEO_KBPS: u32 = 5000;

struct ActiveEncoder {
    codec: VideoCodec,
    element: gst::Element,
    applied: (u32, u32),
}

#[derive(Clone, Copy, PartialEq)]
enum VideoLimit {
    Normal,
    Reduced,
}

impl VideoLimit {
    fn new(reduced: bool) -> Self {
        if reduced { Self::Reduced } else { Self::Normal }
    }
}

impl VideoRate {
    fn effective(&self) -> (u32, u32) {
        let (target, peak) = self.requested;
        let shared = *self.shared.lock().expect("video limit lock");
        match (self.limit, shared) {
            (VideoLimit::Normal, VideoLimit::Normal) => self.requested,
            _ => (target.min(REDUCED_VIDEO_KBPS), peak.min(REDUCED_VIDEO_KBPS)),
        }
    }

    fn apply(&mut self, published: &AtomicU32) {
        let (target, peak) = self.effective();
        let again = self.again.part_of(target);
        let rates = (target - again, peak - again);
        // A cap can change the VBR peak alone. The published target is
        // insufficient to tell whether the encoder needs updating.
        if let Some(encoder) = &mut self.encoder
            && encoder.applied != rates
        {
            encoder.codec.set_rate(&encoder.element, rates.0, rates.1);
            encoder.applied = rates;
        }
        published.store(target, Ordering::Relaxed);
    }

    fn attach(&mut self, codec: VideoCodec, element: gst::Element, published: &AtomicU32) {
        self.encoder = Some(ActiveEncoder {
            codec,
            element,
            applied: (0, 0),
        });
        self.apply(published);
    }
}

#[test]
fn a_viewer_limit_never_raises_video_and_restores_the_latest_estimate() {
    let mut rate = VideoRate {
        encoder: None,
        requested: (12000, 16000),
        limit: VideoLimit::Normal,
        shared: Arc::new(Mutex::new(VideoLimit::Normal)),
        again: Again::new(),
    };
    assert_eq!(rate.effective(), (12000, 16000));
    rate.limit = VideoLimit::Reduced;
    assert_eq!(rate.effective(), (5000, 5000));
    rate.requested = (4500, 6500);
    assert_eq!(rate.effective(), (4500, 5000));
    rate.limit = VideoLimit::Normal;
    assert_eq!(rate.effective(), (4500, 6500));
    rate.limit = VideoLimit::Reduced;
    rate.requested = (600, 700);
    assert_eq!(rate.effective(), (600, 700));
    rate.requested = (7000, 9000);
    rate.limit = VideoLimit::Normal;
    assert_eq!(rate.effective(), (7000, 9000));
}

#[test]
fn the_stricter_of_the_presenters_and_the_viewers_limit_counts() {
    let shared: SharedLimit = Arc::new(Mutex::new(VideoLimit::Normal));
    let mut rate = VideoRate {
        encoder: None,
        requested: (12000, 16000),
        limit: VideoLimit::Normal,
        shared: shared.clone(),
        again: Again::new(),
    };
    *shared.lock().unwrap() = VideoLimit::Reduced;
    assert_eq!(rate.effective(), (5000, 5000));
    rate.limit = VideoLimit::Reduced;
    *shared.lock().unwrap() = VideoLimit::Normal;
    assert_eq!(rate.effective(), (5000, 5000));
    rate.limit = VideoLimit::Normal;
    assert_eq!(rate.effective(), (12000, 16000));
}

#[test]
fn a_computer_without_a_needed_element_is_told_which_one() {
    crate::playback::ensure_gstreamer().unwrap();
    let codec = VideoCodec::resolve_ranking(&[])[0];
    let missing = |source| broadcast_elements(source, codec).find(|element| !loads(element));
    assert_eq!(missing("videotestsrc"), None);
    let source = "clarity-no-such-source";
    assert_eq!(missing(source), Some(source));
    let gap = SharingGap::at(source);
    assert_eq!(gap, SharingGap::Missing(SharingPart::Encoder, source));
}

impl Broadcast {
    pub fn start(
        config: BroadcastConfig,
    ) -> Result<(Self, mpsc::UnboundedReceiver<BroadcastEvent>), BroadcastError> {
        crate::playback::ensure_gstreamer()
            .map_err(|error| BroadcastError::Init(error.to_string()))?;
        let source_element = config.source.element();
        let codecs = VideoCodec::resolve_ranking(&config.video_codecs);
        let video_codec = codecs[0];
        tracing::info!(offered = ?codecs, "encoding video");
        for element in broadcast_elements(source_element, video_codec) {
            if gst::ElementFactory::find(element).is_none() {
                return Err(BroadcastError::MissingComponent(element));
            }
        }

        let (events, receiver) = mpsc::unbounded_channel();
        let shared = Arc::new(Shared {
            events,
            viewers: Mutex::new(HashMap::new()),
            display_names: Mutex::new(HashMap::new()),
            ice: Mutex::new(ice_endpoints(&config.ice)),
            codecs,
            video_limit: Arc::new(Mutex::new(VideoLimit::Normal)),
            force_relay: config.force_relay,
            ended: AtomicBool::new(false),
            level: Arc::default(),
            audio: Mutex::new(AudioState {
                mode: AudioHeadMode::of(&config.source),
                held: false,
                targets: match &config.audio {
                    AudioCapture::Streams { targets } => targets.clone(),
                    _ => Vec::new(),
                },
                head: AudioHead::Absent,
            }),
            dismantling: Mutex::new(Vec::new()),
        });

        let pipeline = gst::Pipeline::new();
        // The capture source offers the compositor's PipeWire clock, which the
        // pipeline would otherwise adopt — and in some sessions that clock
        // never advances, freezing every buffer timestamp at zero so all but
        // the first frame is discarded downstream as a duplicate. Frame
        // timestamps must come from the same clock the RTP stack paces by.
        pipeline.use_clock(Some(&gst::SystemClock::obtain()));
        let start_error = |error: gst::glib::BoolError| BroadcastError::Start(error.to_string());
        let audio_mode = AudioHeadMode::of(&config.source);
        let share = Share::of(&config.source);
        let frame_rate = config.frame_rate.clamp(1, 120) as i32;
        let (head, capture) = build_source_head(config.source, frame_rate, &shared.events)?;
        // The source's frames are normalized once, ahead of the tee: converted
        // out of the capture buffer pool immediately (compositors stop
        // delivering when their small pool is held downstream), scaled to at
        // most the configured capture ceiling (1440p by default, the web
        // client's; raw 4K makes software encoding unsustainable) — and
        // reduced to the one format the encoders consume, so per-viewer
        // branches do no conversion work.
        let convert = gst::ElementFactory::make("videoconvert")
            .build()
            .map_err(start_error)?;
        let scale = gst::ElementFactory::make("videoscale")
            .build()
            .map_err(start_error)?;
        // Normalize to a constant frame rate at the profile's target: a
        // 60/120 Hz capture is thinned to the cap, and a static screen's
        // occasional keepalive frames are duplicated up to it. The
        // duplication is what lets the encoder converge on quality:
        // compositors only deliver frames on damage, NVENC budgets bits per
        // frame, and a screen that stops moving right after a scroll would
        // otherwise keep its last motion-quality frame nearly forever,
        // receiving one small refinement installment per keepalive. At a
        // constant rate the idle bitrate budget is spent sharpening within a
        // second, after which duplicated frames encode as skips that cost
        // almost nothing.
        let videorate = gst::ElementFactory::make("videorate")
            .build()
            .map_err(start_error)?;
        // The target size is computed here, never left to caps fixation:
        // open-ended ranges make the scaler guess (it broke aspect on 4K and
        // overflowed on real compositor caps). The filter starts format-only
        // and is pinned to an exact size as soon as the source's actual pixel
        // dimensions are known — which also adapts if the captured source
        // changes size mid-stream.
        let raw_format = video_codec.raw_format();
        let normalize = gst::ElementFactory::make("capsfilter")
            .property(
                "caps",
                gst::Caps::builder("video/x-raw")
                    .field("format", raw_format)
                    .field("colorimetry", crate::colors::OURS)
                    .field("framerate", gst::Fraction::new(frame_rate, 1))
                    .build(),
            )
            .build()
            .map_err(start_error)?;
        let capture_ceiling = config
            .capture_ceiling
            .map_or(DEFAULT_CAPTURE_CEILING, |(width, height)| {
                (i64::from(width.max(2)), i64::from(height.max(2)))
            });
        wire_caps_notify(&head, &normalize, raw_format, capture_ceiling, frame_rate)?;
        let tail = [convert, scale, videorate, normalize.clone()];
        // Zero viewers is a legal steady state: the tee must run unlinked
        // before the first admission and after the last departure.
        let tee = gst::ElementFactory::make("tee")
            .property("allow-not-linked", true)
            .build()
            .map_err(start_error)?;
        pipeline
            .add_many(&head)
            .map_err(|error| BroadcastError::Start(error.to_string()))?;
        pipeline
            .add_many(&tail)
            .map_err(|error| BroadcastError::Start(error.to_string()))?;
        pipeline
            .add(&tee)
            .map_err(|error| BroadcastError::Start(error.to_string()))?;
        gst::Element::link_many(&head).map_err(start_error)?;
        gst::Element::link_many(&tail).map_err(start_error)?;
        head.last()
            .expect("the source head is never empty")
            .link(&tail[0])
            .map_err(start_error)?;
        tail.last()
            .expect("the tail is never empty")
            .link(&tee)
            .map_err(start_error)?;

        // Presenter self-preview: a leaky branch off the tee that renders the
        // captured frames to RGBA for the local UI. Leaky so a slow preview
        // drops frames instead of stalling the viewers' encode branches.
        if let Some(frames) = &config.preview_frames {
            let queue = gst::ElementFactory::make("queue")
                .property_from_str("leaky", "downstream")
                .property("max-size-buffers", 2u32)
                .property("max-size-bytes", 0u32)
                .property("max-size-time", 0u64)
                .build()
                .map_err(start_error)?;
            let convert = gst::ElementFactory::make("videoconvert")
                .build()
                .map_err(start_error)?;
            let sink = frame_appsink(frames.clone()).map_err(BroadcastError::Start)?;
            let preview = [queue, convert, sink];
            pipeline
                .add_many(&preview)
                .map_err(|error| BroadcastError::Start(error.to_string()))?;
            gst::Element::link_many(&preview).map_err(start_error)?;
            let tee_pad = tee.request_pad_simple("src_%u").ok_or_else(|| {
                BroadcastError::Start("the preview tee pad is unavailable".into())
            })?;
            let queue_sink = preview[0]
                .static_pad("sink")
                .ok_or_else(|| BroadcastError::Start("the preview queue has no sink".into()))?;
            tee_pad
                .link(&queue_sink)
                .map_err(|_| BroadcastError::Start("the preview branch could not link".into()))?;
        }

        let audio_chain = match build_audio_chain(&pipeline, &shared, &config.audio, audio_mode) {
            Ok(chain) => chain,
            Err(reason) => {
                tracing::warn!(%reason, "sharing without audio");
                shared.audio.lock().expect("audio lock").head =
                    AudioHead::degraded(reason, Vec::new());
                None
            }
        };
        let (audio_tee, audio_tail_input) = match audio_chain {
            Some(chain) => {
                tracing::debug!(from = "absent", to = chain.head.label(), "audio head");
                shared.audio.lock().expect("audio lock").head = chain.head;
                (Some(chain.tee), Some(chain.tail_input))
            }
            None => (None, None),
        };

        pipeline
            .set_state(gst::State::Playing)
            .map_err(|error| BroadcastError::Start(error.to_string()))?;

        let shutdown = Arc::new(AtomicBool::new(false));
        let bus_thread = spawn_bus_thread(&pipeline, &tee, audio_tee.as_ref(), &shared, &shutdown)?;

        Ok((
            Self {
                pipeline,
                tee,
                audio_tee,
                shared,
                shutdown,
                bus_thread: Some(bus_thread),
                source_head: Mutex::new(head),
                tail: tail[0].clone(),
                normalize,
                capture_ceiling,
                frame_rate,
                capture: Mutex::new(capture),
                audio_tail_input,
                audio_config: config.audio,
                share: Mutex::new(share),
                on_time: Mutex::new((share != Share::Idle).then(OnTime::new)),
            },
            receiver,
        ))
    }

    /// Park a lost source only if it is still installed. A delayed EOS/error
    /// from a previous pick (even the same HWND) cannot park its replacement.
    pub fn idle_if_source(&mut self, source_id: &str) -> Result<bool, BroadcastError> {
        let current = self
            .source_head
            .get_mut()
            .expect("source lock")
            .first()
            .is_some_and(|head| head.name().as_str() == source_id);
        if current {
            self.idle()?;
        }
        Ok(current)
    }

    /// Swaps the capture head for a new source while every viewer connection,
    /// chat channel, and preview tap keeps running. The old head is parked
    /// under a blocking probe, dismantled, and its capture grant released;
    /// the caps-notify path renegotiates any resolution change downstream, so
    /// the per-viewer encoders and `webrtcbin` bins are never touched. A
    /// real source streams at once unless the share is paused, which it stays
    /// until [`resume`](Self::resume); the idle placeholder always flows.
    pub fn replace_source(&self, source: SourceConfig) -> Result<(), BroadcastError> {
        let audio_mode = AudioHeadMode::of(&source);
        let share_event = match Share::of(&source) {
            Share::Idle => ShareEvent::Idled,
            Share::Live | Share::Paused => ShareEvent::NewSource,
        };
        let (new_head, new_capture) =
            build_source_head(source, self.frame_rate, &self.shared.events)?;
        let raw_format = self.shared.top_codec().raw_format();
        let start_error = |error: gst::glib::BoolError| BroadcastError::Start(error.to_string());

        // Preflight every operation that can run while the old source remains
        // untouched. The new elements stay in Null until the atomic swap.
        if let Err(error) = self.pipeline.add_many(&new_head).map_err(start_error) {
            remove_source_head(&self.pipeline, &new_head);
            return Err(error);
        }
        if let Err(error) = gst::Element::link_many(&new_head).map_err(start_error) {
            remove_source_head(&self.pipeline, &new_head);
            return Err(error);
        }
        if let Err(error) = wire_caps_notify(
            &new_head,
            &self.normalize,
            raw_format,
            self.capture_ceiling,
            self.frame_rate,
        ) {
            remove_source_head(&self.pipeline, &new_head);
            return Err(error);
        }
        {
            let mut head = self.source_head.lock().expect("source lock");
            let old_head = std::mem::take(&mut *head);
            let mut parked_probe = None;
            if let Some(head_src) = old_head
                .last()
                .and_then(|element| element.static_pad("src"))
            {
                // Park the old head's streaming thread before unlinking so it
                // can never push into a half-swapped tail. The probe fires
                // once the thread reaches the pad; a stalled source has
                // nothing in flight, which the timeout treats as parked.
                let (parked, wait_parked) = std::sync::mpsc::channel::<()>();
                let probe = head_src.add_probe(gst::PadProbeType::BLOCK_DOWNSTREAM, move |_, _| {
                    let _ = parked.send(());
                    gst::PadProbeReturn::Ok
                });
                let _ = wait_parked.recv_timeout(Duration::from_secs(1));
                if let Some(peer) = head_src.peer() {
                    let _ = head_src.unlink(&peer);
                }
                parked_probe = probe.map(|probe| (head_src, probe));
            }
            // Null downstream-first: flushing the probe's own pad releases
            // the parked streaming thread (a FLUSHING return pauses a source
            // quietly), so the source can then stop its task without
            // deadlocking on the thread parked in the probe.
            for element in old_head.iter().rev() {
                let _ = element.set_state(gst::State::Null);
            }
            gst::Element::unlink_many(&old_head);
            let _ = self.pipeline.remove_many(&old_head);
            if let Some((pad, probe)) = parked_probe {
                pad.remove_probe(probe);
            }
            if let Err(error) =
                activate_source_head(&self.pipeline, &self.tail, &old_head, &new_head)
            {
                *head = old_head;
                return Err(error);
            }
            *head = new_head;
        }
        // The old grant is revoked here, after the pipeline stopped reading
        // from it; while idle no capture exists at all.
        *self.capture.lock().expect("capture lock") = new_capture;
        *self.on_time.lock().expect("timer lock") =
            (audio_mode != AudioHeadMode::Idle).then(OnTime::new);
        // The audio head follows the video source: real capture audio only
        // while a capture is live, silence while idle. Without this the head
        // picked at start (silence for an idle-opened room) would keep
        // playing for the whole broadcast.
        self.replace_audio_head(audio_mode);
        self.transition_share(share_event);
        Ok(())
    }

    /// Swaps the audio head to match the current source, mirroring the video
    /// swap: park, unlink, dismantle, rebuild, relink. A head that cannot be
    /// built (a missing audio server, a vanished application stream) degrades
    /// to the silent placeholder rather than failing the source swap — the
    /// video went through, and audio downgrade is this crate's contract. The
    /// head installed is recorded in [`AudioHead`].
    fn replace_audio_head(&self, mode: AudioHeadMode) {
        let Some(tail_input) = &self.audio_tail_input else {
            return;
        };
        let mut audio = self.shared.audio.lock().expect("audio lock");
        audio.mode = mode;
        self.rebuild_audio(&mut audio, tail_input);
    }

    /// While `held`, viewers hear silence whatever is shared. Letting go brings back at once what
    /// the current source has.
    pub fn hold_audio(&self, held: bool) {
        let Some(tail_input) = &self.audio_tail_input else {
            return;
        };
        let mut audio = self.shared.audio.lock().expect("audio lock");
        if std::mem::replace(&mut audio.held, held) != held {
            self.rebuild_audio(&mut audio, tail_input);
        }
    }

    /// Called on the presenter loop only while live. No timer can outlive a
    /// source change and no WebRTC sender or video element is replaced.
    pub fn recover_audio(&self, now: Instant) {
        let Some(input) = &self.audio_tail_input else {
            return;
        };
        let mut audio = self.shared.audio.lock().expect("audio lock");
        if audio.wanted() != AudioHeadMode::Idle && audio.head.retry_due(now) {
            self.rebuild_audio(&mut audio, input);
        }
    }

    fn rebuild_audio(&self, audio: &mut AudioState, tail_input: &gst::Element) {
        let mode = audio.wanted();
        let old = std::mem::replace(&mut audio.head, AudioHead::Absent);
        let from = old.label();
        if let AudioHead::Degraded { reason, .. } = &old {
            tracing::debug!(%reason, "rebuilding a degraded audio head");
        }
        // Same parking dance as the video head: the streaming thread must be
        // off the tail before anything is unlinked. The old head's elements
        // stay attributable while they leave.
        park_and_discard(&self.shared, &self.pipeline, &old.elements());

        // A per-stream head rebuilds against the CURRENT targets, so a swap
        // back from idle resumes the reconciled mix, not the one from start.
        let audio_config = match &self.audio_config {
            AudioCapture::Streams { .. } => AudioCapture::Streams {
                targets: audio.targets.clone(),
            },
            other => other.clone(),
        };
        let attach = |mode: AudioHeadMode| -> Result<AudioHead, String> {
            let head = build_audio_head(&self.pipeline, &self.shared, &audio_config, mode)?;
            let elements = head.elements();
            let result = (|| {
                let output = elements.last().ok_or("the audio head is empty")?;
                output.link(tail_input).map_err(|error| error.to_string())?;
                for element in elements.iter().rev() {
                    element
                        .sync_state_with_parent()
                        .map_err(|error| error.to_string())?;
                }
                Ok(())
            })();
            match result {
                Ok(()) => Ok(head),
                Err(reason) => {
                    discard_elements(&self.shared, &self.pipeline, &elements);
                    Err(reason)
                }
            }
        };
        let head = attach(mode).unwrap_or_else(|reason| {
            tracing::warn!(%reason, "audio capture unavailable; sending silence");
            let remains = attach(AudioHeadMode::Idle)
                .map(|head| head.elements())
                .unwrap_or_default();
            AudioHead::degraded(reason, remains)
        });
        tracing::debug!(from, to = head.label(), "audio head");
        audio.head = head;
    }

    /// Installed legs only; requested targets that failed to attach are counted separately.
    pub fn outgoing_audio(&self) -> OutgoingAudio {
        let audio = self.shared.audio.lock().expect("audio lock");
        let dbfs = self
            .shared
            .level
            .lock()
            .expect("meter lock")
            .filter(|(at, _)| at.elapsed() < Duration::from_millis(500))
            .map_or(-96, |(_, level)| level);
        match &audio.head {
            AudioHead::Absent
            | AudioHead::Plain {
                kind: PlainAudio::Silence,
                ..
            } => OutgoingAudio::Off,
            AudioHead::Degraded { reason, .. } => OutgoingAudio::Unavailable(reason.clone()),
            AudioHead::Plain {
                kind: PlainAudio::Monitor,
                ..
            } => OutgoingAudio::System { dbfs },
            AudioHead::Plain {
                kind: PlainAudio::Tone,
                ..
            } => OutgoingAudio::TestTone { dbfs },
            AudioHead::Mix(mix) => {
                let mut sources: Vec<_> = mix.legs.keys().cloned().collect();
                sources.sort();
                let missing = audio
                    .targets
                    .iter()
                    .filter(|id| !mix.legs.contains_key(*id))
                    .count();
                OutgoingAudio::Applications {
                    sources,
                    missing,
                    dbfs,
                }
            }
        }
    }

    /// Reconciles the live per-stream audio mix against `targets`: legs for
    /// new targets are added, legs whose target is gone are dismantled, and
    /// the rest keep flowing. The requested set also becomes the mix a
    /// return from idle rebuilds. On a broadcast without a per-stream mix
    /// (no audio, monitor capture, or currently idle) only the stored
    /// targets change. This is the mechanism behind the presenter's audio
    /// watchdog: the excluded application stays out of the mix however late
    /// it starts playing, and applications that begin playing mid-share
    /// become audible without renegotiation.
    pub fn set_audio_streams(&self, targets: &[String]) {
        let mut audio = self.shared.audio.lock().expect("audio lock");
        audio.targets = targets.to_vec();
        let AudioHead::Mix(mix) = &mut audio.head else {
            return;
        };

        let stale: Vec<String> = mix
            .legs
            .keys()
            .filter(|target| !targets.contains(target))
            .cloned()
            .collect();
        for target in stale {
            mix.remove_leg(&target, &self.shared, &self.pipeline);
            tracing::info!(%target, "an audio stream left the shared mix");
        }

        for target in targets {
            if mix.legs.contains_key(target) {
                continue;
            }
            match build_stream_leg(&self.pipeline, &self.shared, &mix.mixer, target) {
                Ok(leg) => {
                    mix.legs.insert(target.clone(), leg);
                    tracing::info!(%target, "an audio stream joined the shared mix");
                }
                Err(reason) => {
                    tracing::warn!(%target, %reason, "an audio stream could not join the mix");
                }
            }
        }
    }

    /// Swaps the current source out for the internal idle placeholder and
    /// releases the screen capture, revoking the compositor's grant. Every
    /// peer connection, chat channel, and preview tap keeps running; going
    /// live again is [`replace_source`](Self::replace_source) with a real
    /// capture.
    pub fn idle(&self) -> Result<(), BroadcastError> {
        self.replace_source(SourceConfig::Idle)
    }

    /// Whether this broadcast carries audio; when it does not, viewers get a
    /// video-only stream.
    pub fn has_audio(&self) -> bool {
        self.audio_tee.is_some()
    }

    /// Builds this viewer's encoder and connection and starts negotiation; the
    /// resulting `Offer` event carries the viewer's id. Adding an id that is
    /// already active does nothing. A connection that cannot be assembled is
    /// taken back out of the pipeline whole before the error returns.
    pub fn add_viewer(
        &self,
        peer_id: &str,
        encoding: EncoderSettings,
    ) -> Result<(), BroadcastError> {
        // Held until the entry is visible, so a pause cannot fall between
        // this viewer's audio valve being set and `transition_share` seeing
        // it. Lock order: share, then viewers.
        let share = self.share.lock().expect("share lock");
        let mut viewers = self.shared.viewers.lock().expect("viewer lock");
        if viewers.contains_key(peer_id) {
            return Ok(());
        }

        let build = |name: &'static str| {
            gst::ElementFactory::make(name)
                .build()
                .map_err(|_| BroadcastError::Viewer(format!("`{name}` is unavailable")))
        };
        // Congestion control is delegated to a GCC estimator, attached to the
        // connection through webrtcbin's aux-sender hook; without the
        // element the viewer holds the ceiling. `claritygccbwe` is the
        // vendored element `ensure_gstreamer` registers, so it is available
        // whenever GStreamer itself initialized; the `rtpgccbwe` check
        // remains as a fallback for a caller that skipped that step.
        let adaptive_bwe = encoding.adaptive
            && (gst::ElementFactory::find("claritygccbwe").is_some()
                || gst::ElementFactory::find("rtpgccbwe").is_some());
        if encoding.adaptive && !adaptive_bwe {
            tracing::warn!(
                "no GCC bandwidth estimator is available; this viewer holds a fixed bitrate"
            );
        }
        let initial_kbps = if adaptive_bwe {
            start_video_kbps(encoding.bitrate_kbps)
        } else {
            encoding.bitrate_kbps
        };
        let target_kbps = Arc::new(AtomicU32::new(initial_kbps));
        let video_bytes_sent = Arc::new(AtomicU64::new(0));
        let again = Again::new();
        let rate_target: RateTarget = Arc::new(Mutex::new(VideoRate {
            encoder: None,
            requested: (initial_kbps, initial_kbps),
            limit: VideoLimit::Normal,
            shared: self.shared.video_limit.clone(),
            again: again.clone(),
        }));
        let incarnation = Incarnation::new(peer_id);
        let webrtc = gst::ElementFactory::make("webrtcbin")
            .property_from_str("bundle-policy", "max-bundle")
            .build()
            .map_err(|_| BroadcastError::Viewer("`webrtcbin` is unavailable".into()))?;
        again.watch(&webrtc);
        if self.shared.force_relay {
            webrtc.set_property_from_str("ice-transport-policy", "relay");
        }
        let ice = self.shared.ice.lock().expect("ice lock").clone();
        ice.bind_local(&webrtc).map_err(BroadcastError::Viewer)?;
        if let Some(stun) = &ice.stun_server {
            webrtc.set_property("stun-server", stun);
        }
        let rotation = RelayRotation::install(ice, |turn| {
            webrtc.emit_by_name::<bool>("add-turn-server", &[turn])
        });

        // Everything assembled so far, for the rollback below: every element
        // joins `branch` before the pipeline, and the audio tee pad is the
        // last thing requested.
        let mut branch = vec![webrtc.clone()];
        let mut audio_budget = None;
        let mut audio_tee_pad: Option<gst::Pad> = None;
        let assembled = (|| -> Result<(Option<gst::Element>, Chat), BroadcastError> {
            self.pipeline
                .add(&webrtc)
                .map_err(|error| BroadcastError::Viewer(error.to_string()))?;
            // The video m-line is declared as a detached transceiver carrying
            // the whole codec ranking; no encoder exists yet. A pad linked
            // here would pin the m-line to its single codec (webrtcbin
            // intersects codec-preferences with pad caps), so the encode
            // branch attaches only once the answer picks — see
            // `apply_negotiated_codec`.
            let video_transceiver = webrtc.emit_by_name::<gst_webrtc::WebRTCRTPTransceiver>(
                "add-transceiver",
                &[
                    &gst_webrtc::WebRTCRTPTransceiverDirection::Sendonly,
                    &offered_caps(&self.shared.codecs),
                ],
            );
            video_transceiver.set_property("do-nack", true);

            // The audio leg feeds the same connection as a second stream.
            let audio_leg_input = if self.audio_tee.is_some() {
                let audio_queue = gst::ElementFactory::make("queue")
                    .property_from_str("leaky", "downstream")
                    .property("max-size-buffers", 8u32)
                    .property("max-size-bytes", 0u32)
                    .property("max-size-time", 0u64)
                    .build()
                    .map_err(|_| BroadcastError::Viewer("`queue` is unavailable".into()))?;
                // The valve serves pause only. While idle the head itself is
                // silence with no capture behind it, and the silence must
                // flow: a valve shut from birth starves the encoder of
                // buffers, caps never reach `webrtcbin`'s audio pad, and the
                // offer for a viewer joining an idle room is never created.
                let audio_valve = build("valve")?;
                audio_valve.set_property("drop", share.drops());
                let audio_encoder = build("opusenc")?;
                audio_encoder.set_property("bitrate", AUDIO_BITRATE_BPS as i32);
                audio_budget = Some(Arc::new(AudioBudget {
                    encoder: audio_encoder.clone(),
                    state: Mutex::new((AudioRate::Full, u32::MAX)),
                }));
                // In-band FEC carries recovery data for the previous packet,
                // but only sizes that redundancy when told how much loss to
                // expect — left at 0 it does nothing. Sized for the loss a
                // congested shared uplink produces (audio competes with video
                // on the same transport); Opus keeps the overhead modest on
                // clean paths.
                audio_encoder.set_property("inband-fec", true);
                audio_encoder.set_property("packet-loss-percentage", 20_i32);
                let audio_payloader = build("rtpopuspay")?;
                audio_payloader.set_property("pt", u32::from(OPUS_PT));
                let mut audio_rtp_caps = gst::Caps::builder("application/x-rtp")
                    .field("media", "audio")
                    .field("encoding-name", "OPUS")
                    .field("clock-rate", 48_000)
                    // The offer is created as soon as the connection is
                    // assembled, usually before the first buffer reaches this
                    // branch, so the m-line is built from these query-time
                    // caps. Without the channel count the rtpmap comes out as
                    // `OPUS/48000`, and browsers, which implement RFC 7587's
                    // `opus/48000/2` verbatim, reject the whole audio section.
                    .field("encoding-params", "2")
                    .field("payload", i32::from(OPUS_PT));
                if gst::ElementFactory::find("rtphdrexttwcc").is_some() {
                    audio_rtp_caps = audio_rtp_caps
                        .field("rtcp-fb-transport-cc", true)
                        .field("extmap-3", TWCC_EXTENSION_URI);
                }
                let audio_caps = gst::ElementFactory::make("capsfilter")
                    .property("caps", audio_rtp_caps.build())
                    .build()
                    .map_err(|_| BroadcastError::Viewer("`capsfilter` is unavailable".into()))?;
                let audio_leg = [
                    audio_queue.clone(),
                    audio_valve.clone(),
                    audio_encoder,
                    audio_payloader,
                    audio_caps.clone(),
                ];
                branch.extend(audio_leg.iter().cloned());
                self.pipeline
                    .add_many(&audio_leg)
                    .map_err(|error| BroadcastError::Viewer(error.to_string()))?;
                gst::Element::link_many(&audio_leg)
                    .map_err(|error| BroadcastError::Viewer(error.to_string()))?;
                // Explicitly m-line 1: an unnumbered request would bind the
                // detached video transceiver at index 0.
                let audio_sink = webrtc.request_pad_simple("sink_1").ok_or_else(|| {
                    BroadcastError::Viewer("the connection rejected an audio stream".into())
                })?;
                audio_sink.set_property("msid", MEDIA_STREAM_ID);
                audio_caps
                    .static_pad("src")
                    .expect("capsfilter has a src pad")
                    .link(&audio_sink)
                    .map_err(|_| {
                        BroadcastError::Viewer(
                            "the audio encoder could not reach the connection".into(),
                        )
                    })?;
                Some((audio_queue, audio_valve))
            } else {
                None
            };
            let (audio_queue, audio_valve) = match audio_leg_input {
                Some((queue, valve)) => (Some(queue), Some(valve)),
                None => (None, None),
            };

            // Create the chat data channel before negotiation so it rides the
            // initial offer rather than forcing a renegotiation. The bin must
            // be at least READY for `create-data-channel` to succeed.
            let _ = webrtc.set_state(gst::State::Ready);
            let chat = create_chat_channel(&webrtc, &self.shared, &incarnation);
            self.wire_viewer_signals(&incarnation, &webrtc);
            if adaptive_bwe {
                wire_gcc_bwe(
                    &webrtc,
                    Arc::clone(&rate_target),
                    encoding.bitrate_kbps,
                    audio_budget.clone(),
                    Arc::clone(&target_kbps),
                    Arc::clone(&video_bytes_sent),
                );
            }
            if audio_queue.is_some()
                && let Some(transceiver) = webrtc
                    .emit_by_name::<Option<gst_webrtc::WebRTCRTPTransceiver>>(
                        "get-transceiver",
                        &[&1i32],
                    )
            {
                transceiver.set_property(
                    "direction",
                    gst_webrtc::WebRTCRTPTransceiverDirection::Sendonly,
                );
                transceiver.set_property("do-nack", true);
            }

            for element in branch.iter().rev() {
                element
                    .sync_state_with_parent()
                    .map_err(|error| BroadcastError::Viewer(error.to_string()))?;
            }
            if let (Some(audio_tee), Some(audio_queue)) = (&self.audio_tee, audio_queue) {
                let pad = audio_tee.request_pad_simple("src_%u").ok_or_else(|| {
                    BroadcastError::Viewer("the audio source could not add another viewer".into())
                })?;
                let linked = pad.link(
                    &audio_queue
                        .static_pad("sink")
                        .expect("queue has a sink pad"),
                );
                audio_tee_pad = Some(pad);
                linked.map_err(|_| {
                    BroadcastError::Viewer("the audio source could not reach the encoder".into())
                })?;
            }
            Ok((audio_valve, chat))
        })();
        let (audio_valve, chat) = match assembled {
            Ok(assembled) => assembled,
            Err(error) => {
                // Nothing of this connection may linger: its callbacks fall
                // silent, its elements stay attributable while they leave,
                // and a requested audio tee pad (whose link was the failing
                // step, so nothing flows through it) is released.
                incarnation.retire();
                self.shared
                    .dismantling
                    .lock()
                    .expect("dismantling lock")
                    .extend(branch.iter().cloned());
                drop(viewers);
                drop(share);
                if let (Some(audio_tee), Some(pad)) = (&self.audio_tee, &audio_tee_pad) {
                    audio_tee.release_request_pad(pad);
                }
                take_out(&self.pipeline, &branch);
                prune_dismantled(&self.shared);
                return Err(error);
            }
        };

        viewers.insert(
            peer_id.to_owned(),
            ViewerEntry {
                rotation: Arc::new(Mutex::new(rotation)),
                incarnation: Arc::clone(&incarnation),
                webrtc: webrtc.clone(),
                audio_valve,
                audio_budget,
                branch,
                audio_tee_pad,
                target_kbps,
                video_bytes_sent,
                video: VideoBranch::Pending,
                rate_target,
                chat,
            },
        );
        drop(viewers);
        drop(share);
        // With the video m-line declared as a detached transceiver, webrtcbin
        // never fires on-negotiation-needed (it only checks on pad and
        // description changes), so the initial offer is kicked explicitly
        // once the connection is fully assembled.
        negotiate(&webrtc, &self.shared, &incarnation, false);
        Ok(())
    }

    /// Gives a viewer the encode branch its answer negotiated (see
    /// [`VideoBranch`]). On the first pick this attaches the whole video
    /// branch (tee pad, queue, valve, encoder chain, connection pad) — no
    /// encoder exists before the pick is known. A later answer picking a
    /// different codec (never expected once preferences narrow, but legal
    /// SDP) swaps the encode chain in place. A failure leaves the viewer
    /// without video (audio and chat continue) rather than failing the
    /// session; the client's escalation rebuild recovers it.
    fn apply_negotiated_codec(
        &self,
        incarnation: &Arc<Incarnation>,
        webrtc: &gst::Element,
        pt: u32,
        codec: VideoCodec,
    ) {
        let (attached, video_bytes_sent, target_kbps) = {
            let mut viewers = self.shared.viewers.lock().expect("viewer lock");
            let Some(entry) = entry_of(&mut viewers, incarnation) else {
                return;
            };
            let attached = match &entry.video {
                VideoBranch::Attached(attached) if attached.codec == codec => return,
                VideoBranch::Attached(attached) => Some(attached.clone()),
                VideoBranch::Pending => None,
                VideoBranch::Unavailable { reason, .. } => {
                    tracing::debug!(
                        peer = %incarnation.peer_id,
                        %reason,
                        "retrying a video branch that was unavailable"
                    );
                    None
                }
            };
            (
                attached,
                Arc::clone(&entry.video_bytes_sent),
                entry.target_kbps.load(Ordering::Relaxed),
            )
        };

        // Build the encode chain first; nothing is touched on failure.
        let built = (|| -> Result<(Vec<gst::Element>, gst::Element), String> {
            let (chain, encoder) = codec.build_encode(target_kbps, pt)?;
            let mut elements = Vec::new();
            // The shared path normalizes to the top codec's raw format; a
            // negotiated codec wanting another format converts locally.
            if codec.raw_format() != self.shared.top_codec().raw_format() {
                let convert = gst::ElementFactory::make("videoconvert")
                    .build()
                    .map_err(|_| "`videoconvert` is unavailable".to_owned())?;
                elements.push(convert);
            }
            elements.extend(chain);
            Ok((elements, encoder))
        })();
        let (encode, encoder) = match built {
            Ok(built) => built,
            Err(reason) => {
                tracing::warn!(
                    peer = %incarnation.peer_id,
                    %reason,
                    "the negotiated codec's encoder could not be built; this viewer gets no new video"
                );
                if attached.is_none() {
                    self.mark_video_unavailable(incarnation, reason);
                }
                return;
            }
        };

        match attached {
            None => self.attach_video_branch(
                incarnation,
                webrtc,
                (codec, encode, encoder),
                video_bytes_sent,
            ),
            Some(attached) => {
                self.swap_encode_chain(incarnation, attached, (codec, encode, encoder))
            }
        }
    }

    /// First-pick path: builds the branch head (queue, valve), links the
    /// encode chain into the connection's declared video m-line, and taps the
    /// source tee last, while committing the branch, so frames only ever
    /// flow into a complete, attributable branch whose valve matches the
    /// share.
    fn attach_video_branch(
        &self,
        incarnation: &Arc<Incarnation>,
        webrtc: &gst::Element,
        (codec, encode, encoder): (VideoCodec, Vec<gst::Element>, gst::Element),
        video_bytes_sent: Arc<AtomicU64>,
    ) {
        // A shallow leaky queue decouples this viewer from the shared source
        // and drops stale frames instead of building latency when the encoder
        // falls behind. The buffer count is the only limit: the byte and time
        // defaults are smaller than single high-resolution frames and would
        // starve the flow entirely.
        let head = gst::ElementFactory::make("queue")
            .property_from_str("leaky", "downstream")
            .property("max-size-buffers", 2u32)
            .property("max-size-bytes", 0u32)
            .property("max-size-time", 0u64)
            .build()
            .map_err(|_| "`queue` is unavailable".to_owned())
            .and_then(|queue| {
                // Shut until the commit sets it against the share.
                let valve = gst::ElementFactory::make("valve")
                    .property("drop", true)
                    .build()
                    .map_err(|_| "`valve` is unavailable".to_owned())?;
                Ok((queue, valve))
            });
        let (queue, valve) = match head {
            Ok(head) => head,
            Err(reason) => {
                self.abandon_video(
                    incarnation,
                    VideoParts {
                        elements: Vec::new(),
                        tee_pad: None,
                        sink_pad: None,
                    },
                    Abandoned::Failed(reason),
                );
                return;
            }
        };
        let mut elements = vec![queue.clone(), valve.clone()];
        elements.extend(encode.iter().cloned());
        // A pad an earlier failed install requested is reused.
        let Some(mut sink_pad) = self.register_video_elements(incarnation, &elements) else {
            return;
        };
        if let Err(reason) =
            self.prepare_video_branch(webrtc, &elements, video_bytes_sent, &mut sink_pad)
        {
            self.abandon_video(
                incarnation,
                VideoParts {
                    elements,
                    tee_pad: None,
                    sink_pad,
                },
                Abandoned::Failed(reason),
            );
            return;
        }
        let sink_pad = sink_pad.expect("a prepared branch holds its connection pad");

        let committed: Result<(), (Option<gst::Pad>, Abandoned)> = {
            let share = self.share.lock().expect("share lock");
            let mut viewers = self.shared.viewers.lock().expect("viewer lock");
            match entry_of(&mut viewers, incarnation) {
                // The viewer left mid-install; its teardown owns the rest.
                None => Err((None, Abandoned::Silently)),
                Some(entry) if matches!(entry.video, VideoBranch::Attached(_)) => {
                    Err((None, Abandoned::Silently))
                }
                Some(entry) => match self.tee.request_pad_simple("src_%u") {
                    None => Err((
                        None,
                        Abandoned::Failed("the source could not add another viewer".into()),
                    )),
                    Some(tee_pad) => {
                        if tee_pad
                            .link(&queue.static_pad("sink").expect("queue has a sink pad"))
                            .is_err()
                        {
                            Err((
                                Some(tee_pad),
                                Abandoned::Failed("the source could not reach the encoder".into()),
                            ))
                        } else {
                            valve.set_property("drop", share.drops());
                            entry.rate_target.lock().expect("rate target lock").attach(
                                codec,
                                encoder,
                                &entry.target_kbps,
                            );
                            tracing::debug!(
                                peer = %incarnation.peer_id,
                                from = entry.video.label(),
                                to = "attached",
                                codec = codec.label(),
                                "video branch"
                            );
                            entry.video = VideoBranch::Attached(AttachedVideo {
                                codec,
                                queue,
                                valve,
                                encode,
                                tee_pad,
                                sink_pad: sink_pad.clone(),
                            });
                            Ok(())
                        }
                    }
                },
            }
        };
        match committed {
            Ok(()) => self.reoffer_once_caps_arrive(incarnation, webrtc, &sink_pad),
            Err((tee_pad, abandoned)) => self.abandon_video(
                incarnation,
                VideoParts {
                    elements,
                    tee_pad,
                    sink_pad: Some(sink_pad),
                },
                abandoned,
            ),
        }
    }

    /// Adds the attach path's elements to the pipeline and links them into
    /// the connection's declared video m-line, leaving the tee untapped.
    /// `sink_pad` holds the connection pad an earlier install kept, or
    /// receives a new one as soon as it is requested, so a failure after that
    /// point can keep it.
    fn prepare_video_branch(
        &self,
        webrtc: &gst::Element,
        elements: &[gst::Element],
        video_bytes_sent: Arc<AtomicU64>,
        sink_pad: &mut Option<gst::Pad>,
    ) -> Result<(), String> {
        self.pipeline
            .add_many(elements)
            .map_err(|error| error.to_string())?;
        gst::Element::link_many(elements).map_err(|error| error.to_string())?;
        if let Some(pad) = sink_pad {
            return Self::link_video_branch(elements, pad);
        }
        // The declared video m-line's pad; requested by name because the
        // transceiver was added detached at index 0.
        let pad = webrtc
            .request_pad_simple("sink_0")
            .ok_or("the connection rejected the video stream")?;
        *sink_pad = Some(pad.clone());
        pad.set_property("msid", MEDIA_STREAM_ID);
        // Count the video RTP bytes entering the connection; the adaptive
        // controller reads its send rate off this counter at the estimator's
        // cadence. The connection pad outlives codec swaps (and is kept
        // across a failed install), so the counter runs for its whole life.
        pad.add_probe(
            gst::PadProbeType::BUFFER | gst::PadProbeType::BUFFER_LIST,
            move |_, info| {
                let bytes = match &info.data {
                    Some(gst::PadProbeData::Buffer(buffer)) => buffer.size() as u64,
                    Some(gst::PadProbeData::BufferList(list)) => {
                        list.iter().map(|buffer| buffer.size() as u64).sum()
                    }
                    _ => 0,
                };
                if bytes > 0 {
                    video_bytes_sent.fetch_add(bytes, Ordering::Relaxed);
                }
                gst::PadProbeReturn::Ok
            },
        );
        Self::link_video_branch(elements, &pad)
    }

    fn link_video_branch(elements: &[gst::Element], pad: &gst::Pad) -> Result<(), String> {
        elements
            .last()
            .expect("the encode chain is never empty")
            .static_pad("src")
            .expect("capsfilter has a src pad")
            .link(pad)
            .map_err(|_| "the encoder could not reach the connection".to_owned())?;
        for element in elements.iter().rev() {
            element
                .sync_state_with_parent()
                .map_err(|error| error.to_string())?;
        }
        Ok(())
    }

    /// The renegotiation the pad request triggers is usually created before
    /// the first buffer traverses the new branch, so the video m-line goes
    /// out without its ssrc, and with it goes the msid that groups both
    /// tracks into one stream for browsers. Re-offer once when the caps
    /// actually reach the connection pad; the ssrc and `msid` are known by
    /// then.
    fn reoffer_once_caps_arrive(
        &self,
        incarnation: &Arc<Incarnation>,
        webrtc: &gst::Element,
        pad: &gst::Pad,
    ) {
        let shared = Arc::clone(&self.shared);
        let hook_incarnation = Arc::clone(incarnation);
        let webrtc_hook = webrtc.clone();
        let offered = Arc::new(AtomicBool::new(false));
        let offered_hook = Arc::clone(&offered);
        pad.connect_notify(Some("caps"), move |pad, _| {
            if pad.current_caps().is_none() || offered_hook.swap(true, Ordering::SeqCst) {
                return;
            }
            negotiate(&webrtc_hook, &shared, &hook_incarnation, false);
        });
        // The caps can land between linking and connecting the handler;
        // offer now if they already did.
        if pad.current_caps().is_some() && !offered.swap(true, Ordering::SeqCst) {
            negotiate(webrtc, &self.shared, incarnation, false);
        }
    }

    /// Later-pick path: replaces the encode chain between the existing valve
    /// and connection pad. The branch's streaming thread is parked under a
    /// blocking probe at the valve, exactly as `replace_source` parks the
    /// capture head; unlike there the probed pad outlives a successful swap,
    /// so the probe is removed afterwards. The old chain is gone once the swap
    /// starts, so a failed install detaches the whole branch.
    fn swap_encode_chain(
        &self,
        incarnation: &Arc<Incarnation>,
        attached: AttachedVideo,
        (codec, encode, encoder): (VideoCodec, Vec<gst::Element>, gst::Element),
    ) {
        if self.register_video_elements(incarnation, &encode).is_none() {
            return;
        }
        let valve_src = attached
            .valve
            .static_pad("src")
            .expect("valve has a src pad");
        let probe = park(&valve_src);
        let old = &attached.encode;
        if let Some(first) = old.first() {
            let _ = valve_src.unlink(&first.static_pad("sink").expect("the chain has a sink pad"));
        }
        if let Some(last) = old.last() {
            let _ = last
                .static_pad("src")
                .expect("the chain has a src pad")
                .unlink(&attached.sink_pad);
        }
        self.retire_video_elements(incarnation, old);
        take_out(&self.pipeline, old);
        prune_dismantled(&self.shared);

        let installed = (|| -> Result<(), String> {
            self.pipeline
                .add_many(&encode)
                .map_err(|error| error.to_string())?;
            gst::Element::link_many(&encode).map_err(|error| error.to_string())?;
            attached
                .valve
                .link(&encode[0])
                .map_err(|error| error.to_string())?;
            encode
                .last()
                .expect("the encode chain is never empty")
                .static_pad("src")
                .expect("capsfilter has a src pad")
                .link(&attached.sink_pad)
                .map_err(|_| "the encoder could not reach the connection".to_owned())?;
            for element in encode.iter().rev() {
                element
                    .sync_state_with_parent()
                    .map_err(|error| error.to_string())?;
            }
            Ok(())
        })();
        match installed {
            Ok(()) => {
                if let Some(probe) = probe {
                    valve_src.remove_probe(probe);
                }
                let committed = {
                    let mut viewers = self.shared.viewers.lock().expect("viewer lock");
                    match entry_of(&mut viewers, incarnation) {
                        Some(entry) => match &mut entry.video {
                            VideoBranch::Attached(current) if current.valve == attached.valve => {
                                tracing::debug!(
                                    peer = %incarnation.peer_id,
                                    from = current.codec.label(),
                                    to = codec.label(),
                                    "video branch codec"
                                );
                                current.codec = codec;
                                current.encode = encode.clone();
                                entry.rate_target.lock().expect("rate target lock").attach(
                                    codec,
                                    encoder,
                                    &entry.target_kbps,
                                );
                                true
                            }
                            _ => false,
                        },
                        None => false,
                    }
                };
                if !committed {
                    // The viewer left mid-swap; its teardown took the head.
                    self.abandon_video(
                        incarnation,
                        VideoParts {
                            elements: encode,
                            tee_pad: None,
                            sink_pad: None,
                        },
                        Abandoned::Silently,
                    );
                }
            }
            Err(reason) => {
                // Still parked: the head leaves this connection's attribution
                // before anything can push into the unlinked valve, and the
                // teardown nulling the valve releases the parked thread with
                // a quiet flush, so the probe is never removed.
                let mut elements = vec![attached.queue.clone(), attached.valve.clone()];
                elements.extend(encode);
                self.abandon_video(
                    incarnation,
                    VideoParts {
                        elements,
                        tee_pad: Some(attached.tee_pad),
                        sink_pad: Some(attached.sink_pad),
                    },
                    Abandoned::Failed(reason),
                );
            }
        }
    }

    /// Registers an install's elements on its connection for error
    /// attribution, handing back the video pad an earlier failed install
    /// kept (if any); `None`, with nothing registered, once the connection is
    /// gone.
    fn register_video_elements(
        &self,
        incarnation: &Arc<Incarnation>,
        elements: &[gst::Element],
    ) -> Option<Option<gst::Pad>> {
        let mut viewers = self.shared.viewers.lock().expect("viewer lock");
        let entry = entry_of(&mut viewers, incarnation)?;
        entry.branch.extend(elements.iter().cloned());
        Some(entry.video.kept_sink_pad())
    }

    /// Moves elements off a connection's attribution into `dismantling`, in
    /// one lock scope so an error they post is always attributable to one of
    /// the two.
    fn retire_video_elements(&self, incarnation: &Arc<Incarnation>, elements: &[gst::Element]) {
        let mut viewers = self.shared.viewers.lock().expect("viewer lock");
        if let Some(entry) = entry_of(&mut viewers, incarnation) {
            entry.branch.retain(|element| !elements.contains(element));
        }
        self.shared
            .dismantling
            .lock()
            .expect("dismantling lock")
            .extend(elements.iter().cloned());
    }

    /// Records that this connection gets no video, unless a branch is (or
    /// has meanwhile been) attached.
    fn mark_video_unavailable(&self, incarnation: &Arc<Incarnation>, reason: String) {
        let mut viewers = self.shared.viewers.lock().expect("viewer lock");
        if let Some(entry) = entry_of(&mut viewers, incarnation)
            && !matches!(entry.video, VideoBranch::Attached(_))
        {
            tracing::debug!(
                peer = %incarnation.peer_id,
                from = entry.video.label(),
                to = "unavailable",
                %reason,
                "video branch"
            );
            entry.video = VideoBranch::Unavailable {
                reason,
                sink_pad: entry.video.kept_sink_pad(),
            };
        }
    }

    /// The one rollback path for a video install (see [`VideoBranch`]):
    /// takes `parts` off the connection's attribution and out of the
    /// pipeline, unlinking a linked tee tap first under an idle probe and
    /// releasing it. The connection's video pad is never released here: a
    /// failed install keeps it in `Unavailable` for the next attach, and a
    /// connection that is gone leaves it to its own teardown, as it does the
    /// tee tap.
    fn abandon_video(
        &self,
        incarnation: &Arc<Incarnation>,
        parts: VideoParts,
        abandoned: Abandoned,
    ) {
        let VideoParts {
            elements,
            tee_pad,
            sink_pad,
        } = parts;
        let owned = {
            let mut viewers = self.shared.viewers.lock().expect("viewer lock");
            let owned = match entry_of(&mut viewers, incarnation) {
                Some(entry) => {
                    entry.branch.retain(|element| !elements.contains(element));
                    if let Abandoned::Failed(reason) = &abandoned {
                        // A swap's failure detaches the attached branch itself;
                        // an attach's failure leaves any branch that won.
                        let ours = match &entry.video {
                            VideoBranch::Attached(current) => elements.contains(&current.valve),
                            VideoBranch::Pending | VideoBranch::Unavailable { .. } => true,
                        };
                        if ours {
                            tracing::debug!(
                                peer = %incarnation.peer_id,
                                from = entry.video.label(),
                                to = "unavailable",
                                %reason,
                                "video branch"
                            );
                            entry.video = VideoBranch::Unavailable {
                                reason: reason.clone(),
                                sink_pad: sink_pad.or_else(|| entry.video.kept_sink_pad()),
                            };
                            entry.rate_target.lock().expect("rate target lock").encoder = None;
                        }
                    }
                    true
                }
                None => false,
            };
            self.shared
                .dismantling
                .lock()
                .expect("dismantling lock")
                .extend(elements.iter().cloned());
            owned
        };
        if let Abandoned::Failed(reason) = &abandoned {
            tracing::warn!(
                peer = %incarnation.peer_id,
                %reason,
                "the negotiated video branch could not be installed; this viewer gets no video"
            );
        }
        let tee_pad = tee_pad.filter(|_| owned);
        let shared = Arc::clone(&self.shared);
        let pipeline = self.pipeline.clone();
        let take_down = move || {
            take_out(&pipeline, &elements);
            prune_dismantled(&shared);
        };
        match tee_pad {
            // Unlinked under an idle probe, exactly as `dismantle_viewer`
            // does, so the tee's streaming thread never pushes into a
            // half-removed branch.
            Some(tee_pad) if tee_pad.is_linked() => {
                let tee = self.tee.clone();
                tee_pad.add_probe(gst::PadProbeType::IDLE, move |pad, _| {
                    if let Some(peer) = pad.peer() {
                        let _ = pad.unlink(&peer);
                    }
                    tee.release_request_pad(pad);
                    take_down();
                    gst::PadProbeReturn::Remove
                });
            }
            Some(tee_pad) => {
                self.tee.release_request_pad(&tee_pad);
                take_down();
            }
            None => take_down(),
        }
    }

    pub fn send_marker(&self, signal: &clarity_protocol::StageSignal) {
        if let clarity_protocol::StageSignal::Marker { .. } = signal
            && let Ok(text) = serde_json::to_string(signal)
        {
            for entry in self.shared.viewers.lock().expect("viewer lock").values() {
                // A pointer is gone by the time a channel opens, so it never waits for that.
                if let ChatLink::Open(channel) = &*entry.chat.lock().expect("chat lock") {
                    send_chat_string(Some(channel), &text);
                }
            }
        }
    }

    /// Sends a chat message to every viewer over their data channels. A viewer
    /// who still connects gets it when the channel opens.
    pub fn send_chat(&self, text: &str) {
        if ChatMessage::from_json(text).is_none() {
            tracing::warn!("dropping an invalid outbound chat payload");
            return;
        }
        let viewers = self.shared.viewers.lock().expect("viewer lock");
        for entry in viewers.values() {
            say(&entry.chat, text);
        }
    }

    /// Records the server-known display name chat from this viewer is stamped
    /// with when relayed; `None` falls back to "Viewer".
    pub fn set_viewer_display_name(&self, peer_id: &str, display_name: Option<&str>) {
        let mut names = self.shared.display_names.lock().expect("display name lock");
        match display_name {
            Some(name) => {
                names.insert(peer_id.to_owned(), name.to_owned());
            }
            None => {
                names.remove(peer_id);
            }
        }
    }

    /// The display name relayed chat from this viewer is stamped with, if one
    /// is recorded. [`remove_viewer`](Self::remove_viewer) forgets it, so a
    /// caller rebuilding a connection carries it across the rebuild.
    pub fn viewer_display_name(&self, peer_id: &str) -> Option<String> {
        self.shared
            .display_names
            .lock()
            .expect("display name lock")
            .get(peer_id)
            .cloned()
    }

    /// Disconnects a viewer and dismantles their encoder branch. The shared
    /// source and all other viewers are untouched. The dismantling itself
    /// happens on a background thread — the bounded ICE-gathering wait it
    /// needs must never stall the caller — so the branch may outlive this
    /// call by a few seconds.
    pub fn remove_viewer(&self, peer_id: &str) {
        remove_viewer_branch(
            &self.shared,
            &self.pipeline,
            &self.tee,
            self.audio_tee.as_ref(),
            peer_id,
            None,
        );
    }

    /// Applies a viewer's SDP answer; their queued candidates are flushed once
    /// it takes effect. An answer to an offer an ICE restart superseded is
    /// dropped when that can be told (see [`OfferPacing`]); every other
    /// answer, unreadable ones included, settles the offer round.
    pub fn accept_answer(&self, peer_id: &str, sdp: &str) -> Result<(), BroadcastError> {
        let viewer = self.viewer(peer_id);
        let Ok(message) = gst_sdp::SDPMessage::parse_buffer(sdp.as_bytes()) else {
            // Nothing will answer the outstanding offer now, so its round
            // must not wait forever.
            if let Some((incarnation, webrtc, _)) = &viewer {
                answer_settled(webrtc, &self.shared, incarnation);
            }
            return Err(BroadcastError::InvalidSdp);
        };
        let Some((incarnation, webrtc, current)) = viewer else {
            return Ok(());
        };
        if incarnation.answer_arrived(reuses_ice_credentials(&webrtc, &message))
            == AnswerVerdict::Superseded
        {
            tracing::debug!(
                peer = peer_id,
                "dropping the answer to an offer an ICE restart superseded"
            );
            return Ok(());
        }
        let negotiated = negotiated_video_codec(&message, &self.shared.codecs);
        let answer =
            gst_webrtc::WebRTCSessionDescription::new(gst_webrtc::WebRTCSDPType::Answer, message);

        // Honour the answer's codec pick before media starts. The offer
        // advertised every ranked codec; the pick decides which encoder the
        // branch attaches (or swaps to), and the transceiver preferences
        // narrow to it so ICE-restart re-offers cannot flip the codec
        // mid-stream.
        match negotiated {
            None => {
                tracing::warn!(
                    peer = peer_id,
                    "the answer accepted no offered video codec; this viewer gets audio and chat only"
                );
                self.mark_video_unavailable(
                    &incarnation,
                    "the answer accepted no offered video codec".into(),
                );
            }
            Some((pt, codec)) => {
                if codec != current {
                    tracing::info!(peer = peer_id, offered = ?current, picked = ?codec, "the answer picked another codec");
                }
                self.apply_negotiated_codec(&incarnation, &webrtc, pt, codec);
                narrow_codec_preferences(&webrtc, codec, pt);
            }
        }
        let shared = Arc::clone(&self.shared);
        let settled_webrtc = webrtc.clone();
        let applied = gst::Promise::with_change_func(move |reply| {
            // A retired connection's round no longer matters.
            if !incarnation.is_live() {
                return;
            }
            // webrtcbin reports a rejected description as an `error` field.
            let rejected = match reply {
                Ok(Some(structure)) => structure.has_field("error"),
                Ok(None) => false,
                Err(_) => true,
            };
            if rejected {
                tracing::warn!(peer = %incarnation.peer_id, "a viewer answer could not be applied");
            } else {
                for (mline, candidate) in incarnation.remote_description_applied() {
                    settled_webrtc.emit_by_name::<()>("add-ice-candidate", &[&mline, &candidate]);
                }
            }
            answer_settled(&settled_webrtc, &shared, &incarnation);
        });
        webrtc.emit_by_name::<()>("set-remote-description", &[&answer, &applied]);
        Ok(())
    }

    /// The current connection for `peer_id` — its incarnation, its
    /// `webrtcbin`, and the codec it encodes with (the top-ranked one until a
    /// branch attaches).
    fn viewer(&self, peer_id: &str) -> Option<(Arc<Incarnation>, gst::Element, VideoCodec)> {
        let viewers = self.shared.viewers.lock().expect("viewer lock");
        viewers.get(peer_id).map(|entry| {
            (
                Arc::clone(&entry.incarnation),
                entry.webrtc.clone(),
                entry
                    .video
                    .codec()
                    .unwrap_or_else(|| self.shared.top_codec()),
            )
        })
    }

    /// Accepts a viewer's ICE candidate, in any order relative to the answer.
    pub fn add_remote_candidate(&self, peer_id: &str, sdp_m_line_index: u32, candidate: &str) {
        if candidate.trim().is_empty() {
            return;
        }
        let Some((incarnation, webrtc, _)) = self.viewer(peer_id) else {
            return;
        };
        if let Some((mline, candidate)) = incarnation.accept_candidate(sdp_m_line_index, candidate)
        {
            webrtc.emit_by_name::<()>("add-ice-candidate", &[&mline, &candidate]);
        }
    }

    /// Renegotiates this viewer's transport, producing a fresh `Offer` event
    /// with `ice_restart` set. Media to other viewers is unaffected.
    /// Returns false if the transport requires replacement to use fresh TURN credentials.
    pub fn restart_ice(&self, peer_id: &str) -> bool {
        let (incarnation, webrtc, rotation) = {
            let viewers = self.shared.viewers.lock().expect("viewer lock");
            let Some(entry) = viewers.get(peer_id) else {
                return true;
            };
            (
                entry.incarnation.clone(),
                entry.webrtc.clone(),
                entry.rotation.clone(),
            )
        };
        let ice = self.shared.ice.lock().expect("ice lock").clone();
        if !rotation.lock().expect("relay lock").apply(&ice, &webrtc) {
            return false;
        }
        negotiate(&webrtc, &self.shared, &incarnation, true);
        true
    }

    /// Overrides this viewer's video bitrate immediately, without
    /// renegotiation. On an adaptive viewer the estimator's next update takes
    /// over again; this is primarily for fixed-bitrate viewers.
    pub fn set_bitrate(&self, peer_id: &str, bitrate_kbps: u32) {
        let viewers = self.shared.viewers.lock().expect("viewer lock");
        if let Some(entry) = viewers.get(peer_id) {
            if let Some(budget) = &entry.audio_budget {
                budget.update(Instant::now(), bitrate_kbps, Some(u32::MAX));
            }
            let mut rate = entry.rate_target.lock().expect("rate target lock");
            rate.requested = (bitrate_kbps, bitrate_kbps);
            rate.apply(&entry.target_kbps);
        }
    }

    /// Caps the video of every viewer, now and later, at
    /// [`REDUCED_VIDEO_KBPS`], or lifts that again. A viewer who asked for
    /// less keeps their own cap.
    pub fn limit_video(&self, reduced: bool) {
        *self.shared.video_limit.lock().expect("video limit lock") = VideoLimit::new(reduced);
        let viewers = self.shared.viewers.lock().expect("viewer lock");
        for entry in viewers.values() {
            let mut rate = entry.rate_target.lock().expect("rate target lock");
            rate.apply(&entry.target_kbps);
        }
    }

    /// Stops media flow to every viewer while keeping their connections
    /// negotiated; [`resume`](Self::resume) restarts flow without any
    /// renegotiation. Viewers added while paused start paused. Only a live
    /// share pauses: the idle placeholder always flows, so parking clears a
    /// pause, while a new source keeps it (see [`Share`]).
    pub fn pause(&self) {
        self.transition_share(ShareEvent::Pause);
    }

    pub fn resume(&self) {
        self.transition_share(ShareEvent::Resume);
    }

    pub fn close(mut self) {
        self.shutdown_internal();
    }

    /// Moves the share state and, when that changes what the valves do,
    /// applies it to every viewer's valves under the same locks a valve is
    /// committed with.
    fn transition_share(&self, event: ShareEvent) {
        let mut share = self.share.lock().expect("share lock");
        let from = *share;
        let to = from.on(event);
        if from == to {
            return;
        }
        *share = to;
        tracing::debug!(?from, ?to, "share");
        if from.drops() != to.drops() {
            let viewers = self.shared.viewers.lock().expect("viewer lock");
            for entry in viewers.values() {
                entry.set_valves(to.drops());
            }
        }
    }

    fn wire_viewer_signals(&self, incarnation: &Arc<Incarnation>, webrtc: &gst::Element) {
        {
            let shared = Arc::clone(&self.shared);
            let incarnation = Arc::clone(incarnation);
            let webrtc_clone = webrtc.clone();
            webrtc.connect("on-negotiation-needed", false, move |_| {
                negotiate(&webrtc_clone, &shared, &incarnation, false);
                None
            });
        }
        {
            let events = self.shared.events.clone();
            let incarnation = Arc::clone(incarnation);
            webrtc.connect("on-ice-candidate", false, move |values| {
                let Ok(mline) = values[1].get::<u32>() else {
                    return None;
                };
                let Ok(candidate) = values[2].get::<String>() else {
                    return None;
                };
                if !candidate.trim().is_empty() {
                    incarnation.emit(
                        &events,
                        BroadcastEvent::IceCandidate {
                            peer_id: incarnation.peer_id.clone(),
                            candidate,
                            sdp_m_line_index: mline,
                        },
                    );
                }
                None
            });
        }
        {
            let events = self.shared.events.clone();
            let incarnation = Arc::clone(incarnation);
            webrtc.connect_notify(Some("connection-state"), move |element, _| {
                use gst_webrtc::WebRTCPeerConnectionState as S;
                let state = match element.property::<S>("connection-state") {
                    S::New => ConnectionState::New,
                    S::Connecting => ConnectionState::Connecting,
                    S::Connected => ConnectionState::Connected,
                    S::Disconnected => ConnectionState::Disconnected,
                    S::Failed => ConnectionState::Failed,
                    S::Closed => ConnectionState::Closed,
                    _ => return,
                };
                // A retired connection's collapse must not read as its
                // successor failing.
                incarnation.emit(
                    &events,
                    BroadcastEvent::ViewerConnection {
                        peer_id: incarnation.peer_id.clone(),
                        state,
                    },
                );
            });
        }
    }

    fn shutdown_internal(&mut self) {
        // Repeated shutdown (close followed by drop) is a no-op.
        let Some(bus_thread) = self.bus_thread.take() else {
            return;
        };
        let webrtcs: Vec<gst::Element> = {
            let viewers = self.shared.viewers.lock().expect("viewer lock");
            viewers.values().map(|entry| entry.webrtc.clone()).collect()
        };
        let capture = self.capture.lock().expect("capture lock").take();
        let pipeline = self.pipeline.clone();
        let shutdown = Arc::clone(&self.shutdown);
        // The gathering settle and the state teardown can stall for seconds;
        // they run on a background thread so close() and drop return
        // promptly (the caller is typically the GUI thread).
        crate::teardown::spawn_teardown("clarity-media-broadcast-teardown", move || {
            let deadline = Instant::now() + Duration::from_secs(5);
            for webrtc in &webrtcs {
                settle_ice_gathering(webrtc, deadline);
            }
            shutdown.store(true, Ordering::SeqCst);
            let _ = pipeline.set_state(gst::State::Null);
            let _ = bus_thread.join();
            // The capture grant outlives the pipeline that reads from it
            // and is revoked only once the pipeline has stopped. (Windows
            // capture holds no grant, so there this drop is a no-op.)
            #[cfg_attr(windows, allow(clippy::drop_non_drop))]
            drop(capture);
        });
    }
}

impl Drop for Broadcast {
    fn drop(&mut self) {
        self.shutdown_internal();
    }
}

/// New transports and the next restart use the latest server set. Healthy
/// connections keep their current allocations without renegotiating.
impl Broadcast {
    pub fn set_ice(&self, configuration: &IceConfiguration) {
        *self.shared.ice.lock().expect("ice lock") = ice_endpoints(configuration);
    }
}

/// The reliable data channel label shared with the web client
/// (`web/src/lib/chat/chat-channel.ts`, `CHAT_CHANNEL_LABEL`). Both sides must
/// use this exact label and the `ChatMessage` JSON envelope so web and native
/// peers interoperate in the same room.
pub(crate) const CHAT_CHANNEL_LABEL: &str = "chat";

/// The presenter's side of the chat with one viewer.
type Chat = Arc<Mutex<ChatLink<gst_webrtc::WebRTCDataChannel>>>;

/// Sends `text` to one viewer, now or once the channel is open.
fn say(chat: &Chat, text: &str) {
    let open = chat.lock().expect("chat lock").send(text);
    send_chat_string(open.as_ref(), text);
}

/// Creates the presenter's side of the reliable chat channel for one viewer and
/// wires incoming messages to relay-and-report. If the platform stack refuses
/// the channel, chat simply stays unavailable for that viewer.
fn create_chat_channel(
    webrtc: &gst::Element,
    shared: &Arc<Shared>,
    incarnation: &Arc<Incarnation>,
) -> Chat {
    let Some(channel) = webrtc.emit_by_name::<Option<gst_webrtc::WebRTCDataChannel>>(
        "create-data-channel",
        &[&CHAT_CHANNEL_LABEL, &None::<gst::Structure>],
    ) else {
        return Arc::new(Mutex::new(ChatLink::Closed));
    };
    let chat = Chat::default();
    // The link holds the open channel, so the channel must not hold the link.
    let opens = Arc::downgrade(&chat);
    channel.connect_on_open(move |channel| {
        if let Some(chat) = opens.upgrade() {
            chat_opened(&chat, channel);
        }
    });
    let closes = Arc::downgrade(&chat);
    channel.connect_on_close(move |channel| {
        if let Some(chat) = closes.upgrade() {
            chat.lock().expect("chat lock").closed(channel);
        }
    });
    let shared = Arc::clone(shared);
    let incarnation = Arc::clone(incarnation);
    channel.connect_on_message_string(move |_channel, message| {
        // A retired connection's last messages are not relayed under the id
        // its successor now holds.
        if let Some(text) = message
            && incarnation.is_live()
        {
            relay_chat(&shared, &incarnation, text);
        }
    });
    chat
}

/// Fans a viewer's message out to every *other* viewer and reports it to the
/// presenter, so one broadcast acts as the chat hub without the server.
///
/// The envelope's `sender` field is client-asserted, so the hub replaces it
/// with the server-known display name of the peer the payload arrived from; a
/// viewer cannot speak as the presenter or another viewer. A payload that is
/// not a `ChatMessage` envelope is dropped, matching the web hub.
fn relay_chat(shared: &Arc<Shared>, incarnation: &Arc<Incarnation>, text: &str) {
    use clarity_protocol::StageSignal;
    let from = incarnation.peer_id.as_str();
    if text.len() <= 256
        && let Ok(signal) = serde_json::from_str::<StageSignal>(text)
    {
        if let StageSignal::VideoLimit { reduced } = signal {
            let viewers = shared.viewers.lock().expect("viewer lock");
            if let Some(entry) = viewers.get(from)
                && Arc::ptr_eq(&entry.incarnation, incarnation)
            {
                let mut rate = entry.rate_target.lock().expect("rate target lock");
                rate.limit = VideoLimit::new(reduced);
            }
            return;
        }
        if matches!(signal, StageSignal::Marker { .. }) {
            return;
        }
        let _ = shared.events.send(BroadcastEvent::Stage {
            peer_id: from.into(),
            signal,
        });
        return;
    }
    let Some(message) = ChatMessage::from_json(text) else {
        tracing::warn!(viewer = %from, "dropping a chat payload that is not a ChatMessage envelope");
        return;
    };
    let sender = shared
        .display_names
        .lock()
        .expect("display name lock")
        .get(from)
        .cloned()
        .unwrap_or_else(|| "Viewer".to_owned());
    let Some(stamped) = (ChatMessage {
        sender,
        text: message.text,
    })
    .to_json() else {
        tracing::warn!(viewer = %from, "dropping a chat payload whose stamped envelope is too large");
        return;
    };
    {
        let viewers = shared.viewers.lock().expect("viewer lock");
        for (peer, entry) in viewers.iter() {
            if peer != from {
                say(&entry.chat, &stamped);
            }
        }
    }
    let _ = shared.events.send(BroadcastEvent::Chat {
        peer_id: from.to_owned(),
        text: stamped,
    });
}

/// Sends `text` on a data channel when it is open, ignoring it otherwise.
pub(crate) fn send_chat_string(channel: Option<&gst_webrtc::WebRTCDataChannel>, text: &str) {
    if let Some(channel) = channel
        && channel.ready_state() == gst_webrtc::WebRTCDataChannelState::Open
        && text.len() <= CHAT_MAX_PAYLOAD_BYTES
        && chat_send_fits_buffer(channel.buffered_amount(), text.len())
    {
        channel.send_string(Some(text));
    }
}

fn chat_send_fits_buffer(buffered_amount: u64, payload_bytes: usize) -> bool {
    u64::try_from(payload_bytes).is_ok_and(|payload_bytes| {
        buffered_amount <= CHAT_MAX_BUFFERED_BYTES.saturating_sub(payload_bytes)
    })
}

/// Creates and sends an offer to one viewer connection, unless its
/// [`OfferPacing`] folds the request into a follow-up round. An ICE restart
/// is never held back: recovery cannot wait on an answer that may never
/// come, and the restart offer supersedes the outstanding one and reflects
/// the current state. A retired connection never offers.
fn negotiate(
    webrtc: &gst::Element,
    shared: &Arc<Shared>,
    incarnation: &Arc<Incarnation>,
    ice_restart: bool,
) {
    if shared.ended.load(Ordering::SeqCst) || !incarnation.request_offer(ice_restart) {
        return;
    }
    let options = ice_restart.then(|| {
        gst::Structure::builder("options")
            .field("ice-restart", true)
            .build()
    });
    let events = shared.events.clone();
    let incarnation = Arc::clone(incarnation);
    let webrtc_clone = webrtc.clone();
    let promise = gst::Promise::with_change_func(move |reply| {
        // A connection retired while its offer was being created must not
        // install it (starting a gather its teardown then waits on) or send
        // it under the id its successor holds.
        if !incarnation.is_live() {
            return;
        }
        let offer = match reply {
            Ok(Some(structure)) => structure
                .get::<gst_webrtc::WebRTCSessionDescription>("offer")
                .ok(),
            _ => None,
        };
        let Some((offer, sdp)) =
            offer.and_then(|offer| repair::wire_offer(offer.sdp()).ok().map(|sdp| (offer, sdp)))
        else {
            tracing::warn!(peer = %incarnation.peer_id, "an offer could not be created for a viewer");
            // No offer is out, so nothing will be answered; let the next
            // request through rather than waiting forever.
            incarnation.offer_failed();
            return;
        };
        webrtc_clone.emit_by_name::<()>("set-local-description", &[&offer, &None::<gst::Promise>]);
        incarnation.emit(
            &events,
            BroadcastEvent::Offer {
                peer_id: incarnation.peer_id.clone(),
                sdp,
                ice_restart,
            },
        );
    });
    webrtc.emit_by_name::<()>("create-offer", &[&options, &promise]);
}

/// Closes the connection's outstanding offer once an answer to it has been
/// applied, rejected, or found unreadable, and runs the round that was
/// requested meanwhile, if any.
fn answer_settled(webrtc: &gst::Element, shared: &Arc<Shared>, incarnation: &Arc<Incarnation>) {
    if incarnation.answer_settled() {
        negotiate(webrtc, shared, incarnation, false);
    }
}

/// The ICE username fragment a description carries: session-level, or the
/// first m-line's (under max-bundle every m-line shares one).
fn ice_ufrag(sdp: &gst_sdp::SDPMessageRef) -> Option<&str> {
    sdp.attribute_val("ice-ufrag").or_else(|| {
        sdp.medias()
            .find_map(|media| media.attribute_val("ice-ufrag"))
    })
}

/// Whether `answer` carries the ICE credentials of the remote description
/// already applied. JSEP has an answer to an ICE restart bring fresh ones,
/// as browsers do, so an answer with fresh credentials is certainly not for
/// an offer the restart superseded (see [`OfferPacing`]).
fn reuses_ice_credentials(webrtc: &gst::Element, answer: &gst_sdp::SDPMessageRef) -> bool {
    let current = webrtc
        .property::<Option<gst_webrtc::WebRTCSessionDescription>>("current-remote-description");
    match (
        current
            .as_ref()
            .and_then(|current| ice_ufrag(current.sdp())),
        ice_ufrag(answer),
    ) {
        (Some(current), Some(answer)) => current == answer,
        _ => false,
    }
}

/// Waits for ICE gathering to settle before teardown; dismantling a
/// connection mid-gather races inside the platform WebRTC stack and corrupts
/// the heap. Always called from a background thread, never the caller's.
fn settle_ice_gathering(webrtc: &gst::Element, deadline: Instant) {
    while webrtc.property::<gst_webrtc::WebRTCICEGatheringState>("ice-gathering-state")
        == gst_webrtc::WebRTCICEGatheringState::Gathering
        && Instant::now() < deadline
    {
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// Removes a viewer's entry, retires its [`Incarnation`], and dismantles its
/// branch on a background thread, shared by [`Broadcast::remove_viewer`] and
/// the bus watch's error containment; `true` when an entry was removed. With
/// `only`, the entry is removed only while it is still that connection, so
/// containment of a failure the bus attributed to a since-rebuilt connection
/// leaves the rebuilt one alone. The branch moves into `dismantling` under
/// the same viewer lock that drops the entry, so an error the dying
/// connection posts mid-removal is always attributable to one of the two.
fn remove_viewer_branch(
    shared: &Arc<Shared>,
    pipeline: &gst::Pipeline,
    tee: &gst::Element,
    audio_tee: Option<&gst::Element>,
    peer_id: &str,
    only: Option<&Arc<Incarnation>>,
) -> bool {
    let entry = {
        let mut viewers = shared.viewers.lock().expect("viewer lock");
        let current = viewers.get(peer_id).is_some_and(|entry| {
            only.is_none_or(|incarnation| Arc::ptr_eq(incarnation, &entry.incarnation))
        });
        let entry = if current {
            viewers.remove(peer_id)
        } else {
            None
        };
        if let Some(entry) = &entry {
            entry.incarnation.retire();
            shared
                .dismantling
                .lock()
                .expect("dismantling lock")
                .extend(entry.branch.iter().cloned());
        }
        entry
    };
    if entry.is_some() || only.is_none() {
        shared
            .display_names
            .lock()
            .expect("display name lock")
            .remove(peer_id);
    }
    let Some(entry) = entry else {
        return false;
    };
    let shared = Arc::clone(shared);
    let pipeline = pipeline.clone();
    let tee = tee.clone();
    let audio_tee = audio_tee.cloned();
    crate::teardown::spawn_teardown("clarity-media-viewer-teardown", move || {
        settle_ice_gathering(&entry.webrtc, Instant::now() + Duration::from_secs(5));
        dismantle_viewer(&shared, &pipeline, &tee, audio_tee.as_ref(), &entry);
    });
    true
}

/// Unlinks a removed viewer's tee pads, each under its own idle probe so
/// neither streaming thread ever pushes into a half-removed branch; the last
/// probe to run dismantles the elements.
fn dismantle_viewer(
    shared: &Arc<Shared>,
    pipeline: &gst::Pipeline,
    tee: &gst::Element,
    audio_tee: Option<&gst::Element>,
    entry: &ViewerEntry,
) {
    let shared = Arc::clone(shared);
    let pipeline = pipeline.clone();
    let tee = tee.clone();
    let audio_tee = audio_tee.cloned();
    let branch = entry.branch.clone();
    let audio_tee_pad = entry.audio_tee_pad.clone();
    // Detach the audio tap once the video tap is off (or immediately for a
    // viewer whose answer never attached a video branch), then dismantle.
    let after_video = move || match (&audio_tee, &audio_tee_pad) {
        (Some(audio_tee), Some(audio_pad)) => {
            let shared = Arc::clone(&shared);
            let pipeline = pipeline.clone();
            let branch = branch.clone();
            let audio_tee = audio_tee.clone();
            audio_pad.add_probe(gst::PadProbeType::IDLE, move |pad, _| {
                if let Some(peer) = pad.peer() {
                    let _ = pad.unlink(&peer);
                }
                audio_tee.release_request_pad(pad);
                finish_dismantle(&shared, &pipeline, &branch);
                gst::PadProbeReturn::Remove
            });
        }
        _ => finish_dismantle(&shared, &pipeline, &branch),
    };
    match &entry.video {
        VideoBranch::Attached(attached) => {
            attached
                .tee_pad
                .add_probe(gst::PadProbeType::IDLE, move |pad, _| {
                    if let Some(peer) = pad.peer() {
                        let _ = pad.unlink(&peer);
                    }
                    tee.release_request_pad(pad);
                    after_video();
                    gst::PadProbeReturn::Remove
                });
        }
        VideoBranch::Pending | VideoBranch::Unavailable { .. } => after_video(),
    }
}

/// Stops, unlinks, and removes a prepared source head. Safe for partially-added
/// heads, so preflight and activation failures share one cleanup path.
fn remove_source_head(pipeline: &gst::Pipeline, head: &[gst::Element]) {
    if let Some(src) = head.last().and_then(|element| element.static_pad("src"))
        && let Some(peer) = src.peer()
    {
        let _ = src.unlink(&peer);
    }
    for element in head.iter().rev() {
        let _ = element.set_state(gst::State::Null);
    }
    gst::Element::unlink_many(head);
    for element in head.iter().rev() {
        let _ = pipeline.remove(element);
    }
}

/// Activates a preflighted replacement, restoring `old_head` if linking or
/// state synchronization fails after the old source has been detached.
fn activate_source_head(
    pipeline: &gst::Pipeline,
    tail: &gst::Element,
    old_head: &[gst::Element],
    new_head: &[gst::Element],
) -> Result<(), BroadcastError> {
    let start_error = |error: gst::glib::BoolError| BroadcastError::Start(error.to_string());
    let activation = (|| -> Result<(), BroadcastError> {
        new_head
            .last()
            .expect("the source head is never empty")
            .link(tail)
            .map_err(start_error)?;
        for element in new_head.iter().rev() {
            element
                .sync_state_with_parent()
                .map_err(|error| BroadcastError::Start(error.to_string()))?;
        }
        Ok(())
    })();
    if let Err(error) = activation {
        remove_source_head(pipeline, new_head);
        if let Err(rollback) = restore_source_head(pipeline, tail, old_head) {
            return Err(BroadcastError::Start(format!(
                "{error}; restoring the previous source also failed: {rollback}"
            )));
        }
        return Err(error);
    }
    Ok(())
}

/// Reinstalls the previous head after activation of its replacement failed.
fn restore_source_head(
    pipeline: &gst::Pipeline,
    tail: &gst::Element,
    head: &[gst::Element],
) -> Result<(), BroadcastError> {
    let start_error = |error: gst::glib::BoolError| BroadcastError::Start(error.to_string());
    pipeline.add_many(head).map_err(start_error)?;
    gst::Element::link_many(head).map_err(start_error)?;
    head.last()
        .expect("the source head is never empty")
        .link(tail)
        .map_err(start_error)?;
    for element in head.iter().rev() {
        element
            .sync_state_with_parent()
            .map_err(|error| BroadcastError::Start(error.to_string()))?;
    }
    Ok(())
}

/// Builds the replaceable capture-side element chain for one source and
/// returns it with the capture grant that backs it, if any. The elements are
/// not yet part of a pipeline. `frame_rate` is the profile's target, which a
/// screen source that paces itself (Windows) is asked to produce.
pub(crate) fn build_source_head(
    source: SourceConfig,
    frame_rate: i32,
    events: &mpsc::UnboundedSender<BroadcastEvent>,
) -> Result<(Vec<gst::Element>, Option<CaptureStream>), BroadcastError> {
    // The compositor paces PipeWire captures; only Windows capture needs it.
    #[cfg(not(windows))]
    let _ = (frame_rate, events);
    let start_error = |error: gst::glib::BoolError| BroadcastError::Start(error.to_string());
    match source {
        SourceConfig::Previewed(source, frames) => {
            let (mut head, grant) = build_source_head(*source, frame_rate, events)?;
            match crate::preview::tap(frames) {
                Ok(tap) => head.push(tap),
                // The others can still watch.
                Err(reason) => tracing::warn!(%reason, "sharing without a preview"),
            }
            Ok((head, grant))
        }
        SourceConfig::Synthetic(synthetic) => {
            let source = gst::ElementFactory::make("videotestsrc")
                .property("is-live", true)
                .property_from_str("pattern", "smpte")
                .build()
                .map_err(start_error)?;
            // The Windows package omits Pango and its Cairo dependency.
            // The test pattern works without a timestamp.
            let mut elements = vec![source];
            if gst::ElementFactory::find("timeoverlay").is_some() {
                elements.push(
                    gst::ElementFactory::make("timeoverlay")
                        .build()
                        .map_err(start_error)?,
                );
            }
            let capsfilter = gst::ElementFactory::make("capsfilter")
                .property(
                    "caps",
                    gst::Caps::builder("video/x-raw")
                        .field("width", synthetic.width.max(2) as i32)
                        .field("height", synthetic.height.max(2) as i32)
                        .field(
                            "framerate",
                            gst::Fraction::new(synthetic.frame_rate.max(1) as i32, 1),
                        )
                        .build(),
                )
                .build()
                .map_err(start_error)?;
            elements.push(capsfilter);
            Ok((elements, None))
        }
        SourceConfig::Idle => {
            let source = gst::ElementFactory::make("videotestsrc")
                .property("is-live", true)
                .property_from_str("pattern", "black")
                .build()
                .map_err(start_error)?;
            let capsfilter = gst::ElementFactory::make("capsfilter")
                .property(
                    "caps",
                    gst::Caps::builder("video/x-raw")
                        .field("width", IDLE_WIDTH)
                        .field("height", IDLE_HEIGHT)
                        .field("framerate", gst::Fraction::new(IDLE_FRAME_RATE, 1))
                        .build(),
                )
                .build()
                .map_err(start_error)?;
            Ok((vec![source, capsfilter], None))
        }
        #[cfg(not(windows))]
        SourceConfig::Screen(stream) => {
            use std::os::fd::AsRawFd;
            let source = gst::ElementFactory::make("pipewiresrc")
                .property("fd", stream.fd.as_raw_fd())
                .property("path", stream.node_id.to_string())
                .property("do-timestamp", true)
                // Compositors deliver frames only when the captured
                // content changes; a static screen would otherwise send
                // one frame and starve the encoder, the RTP flow, and the
                // transport feedback that adaptation runs on. Re-sending
                // the last frame keeps everything alive, and an unchanged
                // frame encodes to almost nothing.
                .property("keepalive-time", 500_i32)
                .build()
                .map_err(start_error)?;
            // System-memory frames only: encoder branches consume raw
            // video directly, and DMA-BUF import would require the GL
            // stack this software path does not carry.
            let capsfilter = gst::ElementFactory::make("capsfilter")
                .property("caps", gst::Caps::new_empty_simple("video/x-raw"))
                .build()
                .map_err(start_error)?;
            Ok((vec![source, capsfilter], Some(stream)))
        }
        #[cfg(windows)]
        SourceConfig::Screen(stream) => {
            use crate::capture::CaptureTarget;
            // Windows Graphics Capture for displays and windows alike: it
            // works whichever GPU drives the display and draws the cursor.
            let source = if stream.tone_map {
                gst::ElementFactory::make(HDR_SOURCE).property_from_str("tonemap", "reinhard")
            } else {
                gst::ElementFactory::make(SCREEN_SOURCE)
            }
            .property_from_str("capture-api", "wgc")
            .property("show-cursor", stream.show_cursor);
            let source = match stream.target {
                CaptureTarget::Display(monitor) => source.property("monitor-handle", monitor),
                // The client area is the window's content; the frame and
                // title bar are system chrome the viewers do not need.
                CaptureTarget::Window(window) => source
                    .property("window-handle", window)
                    .property_from_str("window-capture-mode", "client"),
            };
            let source = source.build().map_err(start_error)?;
            // Keep EOS out of the shared tail so existing RTP encoders and
            // sinks can receive the idle head and the next capture's stream.
            let target = stream.target;
            let source_id = source.name().to_string();
            let events = events.clone();
            source
                .static_pad("src")
                .expect("capture source pad")
                .add_probe(gst::PadProbeType::EVENT_DOWNSTREAM, move |_, info| {
                    if info
                        .event()
                        .is_some_and(|event| event.type_() == gst::EventType::Eos)
                    {
                        let _ = events.send(capture_lost(&source_id, target));
                        return gst::PadProbeReturn::Drop;
                    }
                    gst::PadProbeReturn::Ok
                });
            // Unlike a compositor, the element paces itself: it emits frames
            // at its negotiated rate, repeating the last one while the screen
            // is still, and would otherwise settle on its 30 fps default. Ask
            // for the profile's rate so Motion captures at 60. System-memory
            // frames only, as on Linux: the encoder branches consume raw
            // video directly.
            let capsfilter = gst::ElementFactory::make("capsfilter")
                .property(
                    "caps",
                    gst::Caps::builder("video/x-raw")
                        .field("format", "BGRA")
                        .field("framerate", gst::Fraction::new(frame_rate, 1))
                        .build(),
                )
                .build()
                .map_err(start_error)?;
            Ok((vec![source, capsfilter], Some(stream)))
        }
    }
}

/// Pins the normalization capsfilter to the source's actual pixel dimensions
/// as soon as — and whenever — they are known, so caps fixation never guesses
/// a size and a mid-stream resolution change re-pins automatically.
pub(crate) fn wire_caps_notify(
    head: &[gst::Element],
    normalize: &gst::Element,
    raw_format: &'static str,
    capture_ceiling: (i64, i64),
    frame_rate: i32,
) -> Result<(), BroadcastError> {
    let source_pad = head
        .first()
        .and_then(|source| source.static_pad("src"))
        .ok_or_else(|| BroadcastError::Start("the source has no output".into()))?;
    let normalize = normalize.clone();
    source_pad.connect_notify(Some("caps"), move |pad, _| {
        let Some(caps) = pad.current_caps() else {
            return;
        };
        let Some(video) = caps.structure(0) else {
            return;
        };
        let (Ok(width), Ok(height)) = (video.get::<i32>("width"), video.get::<i32>("height"))
        else {
            return;
        };
        let (target_width, target_height) =
            fit_within_capture_ceiling(width, height, capture_ceiling);
        normalize.set_property(
            "caps",
            gst::Caps::builder("video/x-raw")
                .field("format", raw_format)
                .field("colorimetry", crate::colors::OURS)
                .field("width", target_width)
                .field("height", target_height)
                .field("pixel-aspect-ratio", gst::Fraction::new(1, 1))
                // Kept on every re-pin: the constant rate is what keeps the
                // encoder refining a static screen (see the videorate above).
                .field("framerate", gst::Fraction::new(frame_rate, 1))
                .build(),
        );
    });
    Ok(())
}

/// What part of the broadcast a bus error originated in, found by walking the
/// source element's parents. The SCTP and DTLS internals that fail when a
/// viewer's browser dies live inside that viewer's `webrtcbin`, so the walk
/// climbs until it reaches a registered branch element (the bin itself, or a
/// branch element outside it matches directly).
enum ErrorScope {
    /// A live viewer's connection; that connection fails alone.
    Viewer(Arc<Incarnation>),
    /// The audio head; audio downgrades and the share continues.
    Audio(AudioFault, gst::Element),
    /// A branch already being dismantled; the collapse keeps posting until
    /// teardown finishes, and there is nothing left to do.
    Dismantling,
    /// The shared pipeline; fatal for the broadcast.
    Shared,
}

fn error_scope(shared: &Shared, source: Option<&gst::Object>) -> ErrorScope {
    let mut current = source.cloned();
    while let Some(object) = current {
        if let Some(element) = object.downcast_ref::<gst::Element>() {
            let owner = shared
                .viewers
                .lock()
                .expect("viewer lock")
                .values()
                .find_map(|entry| {
                    entry
                        .branch
                        .contains(element)
                        .then(|| Arc::clone(&entry.incarnation))
                });
            if let Some(incarnation) = owner {
                return ErrorScope::Viewer(incarnation);
            }
            if let Some(fault) = shared.audio.lock().expect("audio lock").head.fault(element) {
                return ErrorScope::Audio(fault, element.clone());
            }
            if shared
                .dismantling
                .lock()
                .expect("dismantling lock")
                .contains(element)
            {
                return ErrorScope::Dismantling;
            }
        }
        current = object.parent();
    }
    ErrorScope::Shared
}

/// A capture source (or the mix carrying the per-stream legs) failed
/// mid-share. The head is marked degraded instead of ending the broadcast,
/// per this crate's audio contract: video and chat continue, and the next
/// live retry or source swap rebuilds the head.
fn degrade_audio_head(shared: &Shared, element: &gst::Element, reason: &str) {
    let mut audio = shared.audio.lock().expect("audio lock");
    let from = audio.head.label();
    if matches!(audio.head, AudioHead::Degraded { .. })
        || audio.head.fault(element) != Some(AudioFault::Head)
    {
        tracing::debug!(%reason, "a degraded audio head posted another error; ignoring it");
        return;
    }
    let remains = audio.head.elements();
    audio.head = AudioHead::degraded(reason.to_owned(), remains);
    tracing::warn!(
        %reason,
        from,
        to = "degraded",
        "audio capture failed; live capture will retry"
    );
}

#[cfg(windows)]
fn windows_target(source: &gst::Element) -> Option<crate::capture::CaptureTarget> {
    use crate::capture::CaptureTarget;
    if !matches!(
        source.factory()?.name().as_str(),
        SCREEN_SOURCE | HDR_SOURCE
    ) {
        return None;
    }
    let window = source.property::<u64>("window-handle");
    Some(if window != 0 {
        CaptureTarget::Window(window)
    } else {
        CaptureTarget::Display(source.property::<u64>("monitor-handle"))
    })
}

#[cfg(windows)]
fn capture_lost(id: &str, target: crate::capture::CaptureTarget) -> BroadcastEvent {
    use crate::capture::CaptureTarget;
    let message = match (target, target.is_live()) {
        (CaptureTarget::Window(_), false) => "The shared window closed.",
        (CaptureTarget::Display(_), false) => "The shared display disconnected.",
        (CaptureTarget::Window(_), true) => "Capture stopped for the shared window.",
        (CaptureTarget::Display(_), true) => "Capture stopped for the shared display.",
    };
    BroadcastEvent::CaptureLost {
        source_id: id.to_owned(),
        message,
    }
}

fn spawn_bus_thread(
    pipeline: &gst::Pipeline,
    tee: &gst::Element,
    audio_tee: Option<&gst::Element>,
    shared: &Arc<Shared>,
    shutdown: &Arc<AtomicBool>,
) -> Result<JoinHandle<()>, BroadcastError> {
    let bus = pipeline
        .bus()
        .ok_or_else(|| BroadcastError::Start("the pipeline has no message bus".into()))?;
    let pipeline = pipeline.clone();
    let tee = tee.clone();
    let audio_tee = audio_tee.cloned();
    let shared = Arc::clone(shared);
    let shutdown = Arc::clone(shutdown);
    std::thread::Builder::new()
        .name("clarity-media-broadcast-bus".into())
        .spawn(move || {
            let mut last_stats = Instant::now();
            while !shutdown.load(Ordering::SeqCst) {
                if let Some(message) = bus.timed_pop(gst::ClockTime::from_mseconds(250)) {
                    use gst::MessageView;
                    match message.view() {
                        MessageView::Error(error) => {
                            // A failure inside one viewer's connection (its
                            // SCTP association collapsing when the browser
                            // tab closes, a branch element giving up) fails
                            // that viewer alone: the branch is dismantled and
                            // the failure surfaced as the viewer's connection
                            // state, which the session layer's recovery
                            // already handles. A failure in the audio head
                            // downgrades audio. Only errors nothing owns end
                            // the share for everyone.
                            #[cfg(windows)]
                            if let Some(source) = message.src().and_then(|obj| obj.downcast_ref::<gst::Element>())
                                && let Some(target) = windows_target(source)
                            {
                                let _ = shared.events.send(capture_lost(&source.name(), target));
                                continue;
                            }
                            match error_scope(&shared, message.src()) {
                                ErrorScope::Viewer(incarnation) => {
                                    tracing::warn!(
                                        peer = %incarnation.peer_id,
                                        error = %error.error(),
                                        "a viewer's connection failed; the share continues without it"
                                    );
                                    if remove_viewer_branch(
                                        &shared,
                                        &pipeline,
                                        &tee,
                                        audio_tee.as_ref(),
                                        &incarnation.peer_id,
                                        Some(&incarnation),
                                    ) {
                                        let _ =
                                            shared.events.send(BroadcastEvent::ViewerConnection {
                                                peer_id: incarnation.peer_id.clone(),
                                                state: ConnectionState::Failed,
                                            });
                                    }
                                    continue;
                                }
                                // An application stream dying mid-share drops
                                // that leg; the next reconcile removes it.
                                ErrorScope::Audio(AudioFault::Leg(target), element) => {
                                    let mut audio = shared.audio.lock().expect("audio lock");
                                    if let AudioHead::Mix(mix) = &mut audio.head
                                        && mix.legs.get(&target).is_some_and(|leg| leg.contains(&element))
                                    {
                                        mix.remove_leg(&target, &shared, &pipeline);
                                    }
                                    tracing::warn!(
                                        %target,
                                        error = %error.error(),
                                        "an audio stream failed; its audio drops from the mix"
                                    );
                                    continue;
                                }
                                ErrorScope::Audio(AudioFault::Head, element) => {
                                    degrade_audio_head(&shared, &element, &error.error().to_string());
                                    continue;
                                }
                                ErrorScope::Dismantling => {
                                    tracing::debug!(
                                        error = %error.error(),
                                        "a dismantling branch posted an error; ignoring it"
                                    );
                                    continue;
                                }
                                ErrorScope::Shared => {}
                            }
                            end(
                                &shared,
                                &format!(
                                    "broadcast pipeline error: {}{}",
                                    error.error(),
                                    error
                                        .debug()
                                        .map(|debug| format!(" ({debug})"))
                                        .unwrap_or_default()
                                ),
                            );
                            return;
                        }
                        MessageView::Eos(_) => {
                            end(&shared, "the source ended");
                            return;
                        }
                        _ => {}
                    }
                }
                if last_stats.elapsed() >= STATS_INTERVAL {
                    last_stats = Instant::now();
                    // Some drivers retry a disconnected display indefinitely.
                    #[cfg(windows)]
                    for source in pipeline.children() {
                        if let Some(target) = windows_target(&source) && !target.is_live() {
                            let _ = shared.events.send(capture_lost(&source.name(), target));
                        }
                    }
                    request_all_stats(&shared);
                }
            }
        })
        .map_err(|error| BroadcastError::Start(error.to_string()))
}

fn request_all_stats(shared: &Arc<Shared>) {
    let peers: Vec<_> = {
        let viewers = shared.viewers.lock().expect("viewer lock");
        viewers
            .values()
            .map(|entry| {
                (
                    Arc::clone(&entry.incarnation),
                    entry.webrtc.clone(),
                    Arc::clone(&entry.target_kbps),
                    Arc::clone(&entry.rate_target),
                    entry.audio_budget.clone(),
                    // Only an attached branch encodes anything; before the
                    // answer, or without an accepted codec, there is none.
                    entry.video.codec(),
                )
            })
            .collect()
    };
    for (incarnation, webrtc, target_kbps, rate, audio, codec) in peers {
        // Fixed-rate senders may have no GCC updates. Coalesce quality requests
        // here rather than reconfiguring an encoder on the data channel thread.
        let again = {
            let mut rate = rate.lock().expect("rate target lock");
            rate.apply(&target_kbps);
            rate.again.clone()
        };
        // GCC may stop notifying once it reaches the floor.
        let audio_target_kbps = audio
            .map(|budget| budget.update(Instant::now(), target_kbps.load(Ordering::Relaxed), None));
        let events = shared.events.clone();
        let promise = gst::Promise::with_change_func(move |reply| {
            let Ok(Some(report)) = reply else {
                return;
            };
            // A retired connection's late report must not reset its
            // successor's baseline or speak for it.
            if !incarnation.is_live() {
                return;
            }
            let parsed = stats::parse_sender_report(report);
            let bitrate = parsed.bytes_sent.and_then(|bytes| {
                let mut baseline = incarnation.stats_baseline.lock().expect("stats lock");
                let bitrate = stats::bitrate_kbps(baseline.as_ref(), bytes);
                *baseline = Some(StatsBaseline {
                    at: Instant::now(),
                    bytes_received: bytes,
                });
                bitrate
            });
            incarnation.emit(
                &events,
                BroadcastEvent::ViewerStats {
                    peer_id: incarnation.peer_id.clone(),
                    stats: SenderStats {
                        bitrate_kbps: bitrate,
                        packets_lost: parsed
                            .packets_lost
                            .map(|lost| (lost - again.packets()).max(0)),
                        packets_sent: parsed.packets_sent,
                        round_trip_ms: parsed.round_trip_ms,
                        audio_target_kbps,
                        target_kbps: target_kbps.load(Ordering::Relaxed),
                        codec: codec.map(|codec| codec.label().to_owned()),
                    },
                },
            );
        });
        webrtc.emit_by_name::<()>("get-stats", &[&None::<gst::Pad>, &promise]);
    }
}

/// The multi-codec caps the video transceiver advertises: one structure per
/// ranked codec, payload types 96 upward in rank order.
fn offered_caps(codecs: &[VideoCodec]) -> gst::Caps {
    let mut caps = gst::Caps::new_empty();
    {
        let caps = caps.get_mut().expect("caps are not yet shared");
        for (index, codec) in codecs.iter().enumerate() {
            caps.append_structure(codec.rtp_structure(96 + index as u32));
        }
    }
    caps
}

/// Which offered codec a viewer's answer accepted: the highest-ranked codec
/// whose payload type appears in the answer's video m-line — rank order is
/// the presenter's, the answer only removes what it cannot decode. `None`
/// when the m-line was rejected or names nothing that was offered. Payload
/// types are the authority (RFC 3264 requires the answer to reuse the
/// offer's), double-checked against the encoding name when the answer
/// carries an rtpmap.
fn negotiated_video_codec(
    answer: &gst_sdp::SDPMessage,
    codecs: &[VideoCodec],
) -> Option<(u32, VideoCodec)> {
    let media = answer
        .medias()
        .find(|media| media.media() == Some("video"))?;
    if media.port() == 0 {
        return None;
    }
    let accepted: Vec<u32> = media
        .formats()
        .filter_map(|format| format.parse().ok())
        .collect();
    for (index, codec) in codecs.iter().enumerate() {
        let pt = 96 + index as u32;
        if !accepted.contains(&pt) {
            continue;
        }
        let name_matches = media
            .caps_from_media(i32::try_from(pt).unwrap_or(96))
            .and_then(|caps| {
                let structure = caps.structure(0)?;
                let name = structure.get::<&str>("encoding-name").ok()?;
                Some(name.eq_ignore_ascii_case(codec.encoding_name()))
            })
            .unwrap_or(true);
        if name_matches {
            return Some((pt, *codec));
        }
    }
    None
}

/// Narrows the video transceiver's preferences to the negotiated codec so
/// later re-offers (ICE restarts, source changes) keep it stable.
fn narrow_codec_preferences(webrtc: &gst::Element, codec: VideoCodec, pt: u32) {
    if let Some(transceiver) =
        webrtc.emit_by_name::<Option<gst_webrtc::WebRTCRTPTransceiver>>("get-transceiver", &[&0i32])
    {
        let mut caps = gst::Caps::new_empty();
        caps.get_mut()
            .expect("caps are not yet shared")
            .append_structure(codec.rtp_structure(pt));
        transceiver.set_property("codec-preferences", caps);
    }
}

/// Attaches a GCC bandwidth estimator to this viewer's connection through
/// webrtcbin's aux-sender hook. The transport-wide estimate has the full
/// audio reserve subtracted even during emergency audio reduction,
/// then drives the encoder one of two ways. The vendored `claritygccbwe`
/// detects the application-limited region itself and holds its estimate
/// through idle periods, so its estimate is applied directly with VBR peak
/// headroom. The stock `rtpgccbwe` fallback collapses its estimate while
/// application limited, so it goes through the adaptive controller, fed a
/// send-rate reading from the video byte counter (video only, so no audio
/// correction). See [`crate::rate`].
fn wire_gcc_bwe(
    webrtc: &gst::Element,
    rate_target: RateTarget,
    ceiling_kbps: u32,
    audio: Option<Arc<AudioBudget>>,
    target_kbps: Arc<AtomicU32>,
    video_bytes_sent: Arc<AtomicU64>,
) {
    let audio_bps = if audio.is_some() {
        AUDIO_BITRATE_BPS
    } else {
        0
    };
    let min_bps = audio_bps.min(FALLBACK_AUDIO_BPS) + VIDEO_MIN_KBPS * 1000;
    let max_bps = audio_bps + ceiling_kbps.saturating_mul(1000);
    let start_bps = audio_bps + start_video_kbps(ceiling_kbps) * 1000;
    webrtc.connect("request-aux-sender", false, move |_| {
        // Prefer the vendored element; fall back to the system plugin for
        // GStreamer installs this crate hasn't registered against (e.g. a
        // test harness that skips `ensure_gstreamer`).
        let bwe = gst::ElementFactory::make("claritygccbwe")
            .build()
            .or_else(|_| gst::ElementFactory::make("rtpgccbwe").build());
        let Ok(bwe) = bwe else {
            return None;
        };
        // The bounds are only settable before the element starts; so is the
        // starting estimate on the stock element (the vendored one accepts
        // live writes, unused here).
        bwe.set_property("min-bitrate", min_bps);
        bwe.set_property("max-bitrate", max_bps);
        bwe.set_property("estimated-bitrate", start_bps);
        // The property doubles as the marker for which element was built:
        // only the vendored one has it, and only the vendored one manages
        // the application-limited region itself.
        let vendored = bwe.find_property("pacing-factor").is_some();
        if vendored {
            bwe.set_property("pacing-factor", 2.5f64);
        }
        let rate_target = Arc::clone(&rate_target);
        let target_kbps = Arc::clone(&target_kbps);
        let video_bytes_sent = Arc::clone(&video_bytes_sent);
        let controller = std::sync::Mutex::new(AdaptiveController::new(
            VIDEO_MIN_KBPS,
            ceiling_kbps,
            start_video_kbps(ceiling_kbps),
        ));
        let audio = audio.clone();
        let sampler = std::sync::Mutex::new(SendRateSampler::new());
        bwe.connect_notify(Some("estimated-bitrate"), move |bwe, _| {
            let estimate = bwe.property::<u32>("estimated-bitrate");
            let estimate_kbps = estimate
                .saturating_sub(audio_bps)
                .max(VIDEO_MIN_KBPS * 1000)
                / 1000;
            let mut command = if vendored {
                // The element holds its estimate through application-limited
                // periods and re-measures on exit, so the estimate is current
                // by construction; second-guessing it here would read its
                // legitimate post-idle settle-down as congestion and back
                // off on top of it.
                rate::trust_estimate(estimate_kbps, VIDEO_MIN_KBPS, ceiling_kbps)
            } else {
                // The stock element's estimate collapses while application
                // limited; the controller compensates, fed a send-rate
                // reading fresh enough to catch busy/static transitions.
                // The byte counter covers video only, so unlike the
                // transport-wide estimate no audio budget is subtracted.
                let actual_kbps = sampler
                    .lock()
                    .expect("send rate lock")
                    .sample(video_bytes_sent.load(Ordering::Relaxed), Instant::now());
                controller
                    .lock()
                    .expect("rate lock")
                    .on_estimate(estimate_kbps, actual_kbps)
            };
            if let Some(audio) = &audio {
                // Give up VBR peak headroom before spending the audio reserve.
                if estimate_kbps == VIDEO_MIN_KBPS {
                    command.max_kbps = command.target_kbps;
                }
                audio.update(Instant::now(), command.target_kbps, Some(estimate));
            }
            // Indirect so the answer-driven codec pick (and any later swap)
            // redirects rate control to the encoder actually in use; before
            // the pick there is nothing to drive.
            let mut rate = rate_target.lock().expect("rate target lock");
            rate.requested = (command.target_kbps, command.max_kbps);
            rate.apply(&target_kbps);
            tracing::debug!(
                estimate_kbps,
                target_kbps = command.target_kbps,
                vendored,
                "gcc estimate"
            );
        });
        Some(bwe.to_value())
    });
}

fn end(shared: &Shared, reason: &str) {
    if !shared.ended.swap(true, Ordering::SeqCst) {
        let _ = shared.events.send(BroadcastEvent::Ended {
            reason: reason.to_owned(),
        });
    }
}

fn dismantle_branch(pipeline: &gst::Pipeline, branch: &[gst::Element]) {
    for element in branch {
        let _ = element.set_state(gst::State::Null);
    }
    remove_each(pipeline, branch);
}

/// Removes each element that is still the pipeline's child. Unlike
/// `remove_many`, an element some other path already removed neither stops
/// the rest nor warns.
fn remove_each(pipeline: &gst::Pipeline, elements: &[gst::Element]) {
    for element in elements {
        if element
            .parent()
            .is_some_and(|parent| &parent == pipeline.upcast_ref::<gst::Object>())
        {
            let _ = pipeline.remove(element);
        }
    }
}

/// Stops elements downstream-first (output last in `elements`) and removes
/// them from the pipeline.
fn take_out(pipeline: &gst::Pipeline, elements: &[gst::Element]) {
    for element in elements.iter().rev() {
        let _ = element.set_state(gst::State::Null);
    }
    remove_each(pipeline, elements);
}

/// Takes elements out of the pipeline while keeping them attributable: an
/// error one of them posted (a source that failed to start, say) can still
/// sit in the bus queue, and must not read as a shared failure.
fn discard_elements(shared: &Shared, pipeline: &gst::Pipeline, elements: &[gst::Element]) {
    if elements.is_empty() {
        return;
    }
    shared
        .dismantling
        .lock()
        .expect("dismantling lock")
        .extend(elements.iter().cloned());
    take_out(pipeline, elements);
    prune_dismantled(shared);
}

/// Parks the streaming thread pushing through `pad` under a blocking probe,
/// so nothing can be pushed into a half-swapped downstream. The probe fires
/// once the thread reaches the pad; a stalled source has nothing in flight,
/// which the timeout treats as parked. Returns the probe for a caller whose
/// pad outlives the swap.
fn park(pad: &gst::Pad) -> Option<gst::PadProbeId> {
    let (parked, wait_parked) = std::sync::mpsc::channel::<()>();
    let probe = pad.add_probe(gst::PadProbeType::BLOCK_DOWNSTREAM, move |_, _| {
        let _ = parked.send(());
        gst::PadProbeReturn::Ok
    });
    let _ = wait_parked.recv_timeout(Duration::from_secs(1));
    probe
}

/// Parks a head at its output (the last element), unlinks it, and discards
/// it. Null downstream-first: flushing the probed pad releases the parked
/// streaming thread so upstream elements can stop.
fn park_and_discard(shared: &Shared, pipeline: &gst::Pipeline, elements: &[gst::Element]) {
    if let Some(output) = elements
        .last()
        .and_then(|element| element.static_pad("src"))
    {
        park(&output);
        if let Some(peer) = output.peer() {
            let _ = output.unlink(&peer);
        }
    }
    discard_elements(shared, pipeline, elements);
}

/// How many dismantled elements stay registered for error attribution after
/// leaving the pipeline. An error a dying connection posted can still sit in
/// the bus queue when its branch is removed; its by-then-unparented source
/// would read as a shared failure and end the broadcast. Generous next to the
/// ~15 elements a branch holds and the 10-viewer room cap, so an entry only
/// falls out long after its bus messages have drained.
const DISMANTLED_HISTORY: usize = 512;

/// Dismantles a removed viewer's branch. The branch stays in `dismantling`
/// for error attribution (see [`DISMANTLED_HISTORY`]); the registry is
/// pruned oldest-first instead of dropping the branch immediately.
fn finish_dismantle(shared: &Shared, pipeline: &gst::Pipeline, branch: &[gst::Element]) {
    dismantle_branch(pipeline, branch);
    prune_dismantled(shared);
}

fn prune_dismantled(shared: &Shared) {
    let mut dismantling = shared.dismantling.lock().expect("dismantling lock");
    let excess = dismantling.len().saturating_sub(DISMANTLED_HISTORY);
    if excess > 0 {
        dismantling.drain(..excess);
    }
}

/// Builds the shared audio path up to its tee: what the presenter hears (the
/// default output's monitor) for a real capture, a quiet tone for the
/// synthetic source. Normalized to the one format the Opus encoders consume
/// so per-viewer branches do no conversion work.
/// The audio side of the pipeline: the fixed tail's tee feeding per-viewer
/// legs, plus the swappable head and the tail element it links into, so
/// [`Broadcast::replace_audio_head`] can rebuild the head when the video
/// source changes.
struct AudioChain {
    tee: gst::Element,
    head: AudioHead,
    tail_input: gst::Element,
}

fn pcm_dbfs(pcm: &[u8]) -> i16 {
    let samples = pcm.as_chunks::<2>().0;
    if samples.is_empty() {
        return -96;
    }
    let energy: f64 = samples
        .iter()
        .map(|&bytes| f64::from(i16::from_le_bytes(bytes)).powi(2))
        .sum();
    (10.0 * (energy / (samples.len() as f64 * 32768.0_f64.powi(2))).log10())
        .round()
        .clamp(-96.0, 0.0) as i16
}

fn build_audio_chain(
    pipeline: &gst::Pipeline,
    shared: &Shared,
    audio: &AudioCapture,
    mode: AudioHeadMode,
) -> Result<Option<AudioChain>, String> {
    if matches!(audio, AudioCapture::Disabled) {
        return Ok(None);
    }
    for element in ["opusenc", "rtpopuspay"] {
        if gst::ElementFactory::find(element).is_none() {
            return Err(format!("the audio component `{element}` is unavailable"));
        }
    }
    // Head elements whose last member's src pad carries the captured audio: a
    // single source directly, or the reconcilable mixer skeleton for
    // per-application streams.
    let head = match build_audio_head(pipeline, shared, audio, mode) {
        Ok(head) => head,
        Err(reason) if mode != AudioHeadMode::Idle => {
            // Preserve the Opus track so a later retry needs no renegotiation.
            let silence = build_audio_head(pipeline, shared, audio, AudioHeadMode::Idle)?;
            AudioHead::degraded(reason, silence.elements())
        }
        Err(reason) => return Err(reason),
    };
    // A chain that cannot be completed leaves nothing behind: the broadcast
    // then runs without audio rather than with orphaned capture elements.
    let mut tail: Vec<gst::Element> = Vec::new();
    let linked = (|| -> Result<gst::Element, String> {
        let convert = make_audio("audioconvert")?;
        let resample = make_audio("audioresample")?;
        let normalize = gst::ElementFactory::make("capsfilter")
            .property(
                "caps",
                gst::Caps::builder("audio/x-raw")
                    .field("format", "S16LE")
                    .field("rate", 48_000)
                    .field("channels", 2)
                    .build(),
            )
            .build()
            .map_err(|error| error.to_string())?;
        let tee = gst::ElementFactory::make("tee")
            .property("allow-not-linked", true)
            .build()
            .map_err(|error| error.to_string())?;
        let level = shared.level.clone();
        normalize
            .static_pad("src")
            .expect("normalize src pad")
            .add_probe(gst::PadProbeType::BUFFER, move |_, info| {
                if let Some(buffer) = info.buffer()
                    && let Ok(map) = buffer.map_readable()
                {
                    let dbfs = pcm_dbfs(map.as_slice());
                    *level.lock().expect("meter lock") = Some((Instant::now(), dbfs));
                }
                gst::PadProbeReturn::Ok
            });
        tail = vec![convert, resample, normalize, tee.clone()];
        pipeline
            .add_many(&tail)
            .map_err(|error| error.to_string())?;
        gst::Element::link_many(&tail).map_err(|error| error.to_string())?;
        head.elements()
            .last()
            .ok_or("the audio head is empty")?
            .link(&tail[0])
            .map_err(|error| error.to_string())?;
        Ok(tee)
    })();
    match linked {
        Ok(tee) => Ok(Some(AudioChain {
            tee,
            tail_input: tail[0].clone(),
            head,
        })),
        Err(reason) => {
            discard_elements(shared, pipeline, &head.elements());
            discard_elements(shared, pipeline, &tail);
            Err(reason)
        }
    }
}

/// The live per-stream mix: a permanent silent leg keeps the mixer producing
/// regardless of how many application legs exist, and each tapped stream is
/// one removable leg keyed by its PipeWire target.
struct AudioMixState {
    /// The permanent silent leg (source, caps) into the mixer.
    skeleton: Vec<gst::Element>,
    mixer: gst::Element,
    legs: std::collections::HashMap<String, Vec<gst::Element>>,
}

impl AudioMixState {
    fn remove_leg(&mut self, target: &str, shared: &Shared, pipeline: &gst::Pipeline) {
        let Some(leg) = self.legs.remove(target) else {
            return;
        };
        if let Some(src) = leg.last().and_then(|element| element.static_pad("src")) {
            park(&src);
            if let Some(peer) = src.peer() {
                let _ = src.unlink(&peer);
                self.mixer.release_request_pad(&peer);
            }
        }
        discard_elements(shared, pipeline, &leg);
    }
}

fn make_audio(name: &'static str) -> Result<gst::Element, String> {
    gst::ElementFactory::make(name)
        .build()
        .map_err(|_| format!("the audio component `{name}` is unavailable"))
}

/// Builds the head for the given mode and adds its elements to the pipeline,
/// returning them with the output element last. While idle every variant is
/// a silent placeholder: no audio device or application stream is tapped at
/// all when nothing is being shared.
/// The one audio format every mixer input is normalized to; `audiomixer`
/// requires identical caps on all of its sink pads.
fn mix_caps() -> gst::Caps {
    gst::Caps::builder("audio/x-raw")
        .field("format", "F32LE")
        .field("layout", "interleaved")
        .field("rate", 48_000)
        .field("channels", 2)
        .build()
}

fn build_audio_head(
    pipeline: &gst::Pipeline,
    shared: &Shared,
    audio: &AudioCapture,
    mode: AudioHeadMode,
) -> Result<AudioHead, String> {
    let plain = |source: gst::Element, kind: PlainAudio| -> Result<AudioHead, String> {
        pipeline.add(&source).map_err(|error| error.to_string())?;
        Ok(AudioHead::Plain { source, kind })
    };
    if mode == AudioHeadMode::Idle {
        let source = gst::ElementFactory::make("audiotestsrc")
            .property("is-live", true)
            .property_from_str("wave", "silence")
            .build()
            .map_err(|error| error.to_string())?;
        return plain(source, PlainAudio::Silence);
    }
    match audio {
        AudioCapture::Disabled => unreachable!("handled by the caller"),
        AudioCapture::SystemMix if mode == AudioHeadMode::Capture => {
            plain(system_audio_source()?, PlainAudio::Monitor)
        }
        AudioCapture::SystemMix => {
            // The synthetic source's soft development tone: audible proof the
            // audio path works without tapping a real device.
            let source = gst::ElementFactory::make("audiotestsrc")
                .property("is-live", true)
                .property("volume", 0.05_f64)
                .property("freq", 440.0_f64)
                .build()
                .map_err(|error| error.to_string())?;
            plain(source, PlainAudio::Tone)
        }
        AudioCapture::Streams { targets } => {
            build_stream_mix(pipeline, shared, targets).map(AudioHead::Mix)
        }
    }
}

/// The reconcilable per-stream mix: silence + mixer as a permanent skeleton
/// (the mixer always produces, however many legs exist), one leg per target.
/// A leg that cannot be built is skipped with a warning — audio downgrades,
/// it never fails the share — and [`Broadcast::set_audio_streams`] adds and
/// removes legs while streaming.
fn build_stream_mix(
    pipeline: &gst::Pipeline,
    shared: &Shared,
    targets: &[String],
) -> Result<AudioMixState, String> {
    let mixer = gst::ElementFactory::make("audiomixer")
        .build()
        .map_err(|_| "the audio component `audiomixer` is unavailable".to_owned())?;
    let mut skeleton: Vec<gst::Element> = Vec::new();
    let built = (|| -> Result<(), String> {
        let silence_source = gst::ElementFactory::make("audiotestsrc")
            .property("is-live", true)
            .property_from_str("wave", "silence")
            .build()
            .map_err(|error| error.to_string())?;
        let silence_caps = gst::ElementFactory::make("capsfilter")
            .property("caps", mix_caps())
            .build()
            .map_err(|error| error.to_string())?;
        skeleton = vec![silence_source, silence_caps];
        pipeline.add(&mixer).map_err(|error| error.to_string())?;
        pipeline
            .add_many(&skeleton)
            .map_err(|error| error.to_string())?;
        gst::Element::link_many(&skeleton).map_err(|error| error.to_string())?;
        skeleton[1].link(&mixer).map_err(|error| error.to_string())
    })();
    if let Err(reason) = built {
        let mut elements = skeleton;
        elements.push(mixer);
        discard_elements(shared, pipeline, &elements);
        return Err(reason);
    }

    let mut legs = std::collections::HashMap::new();
    for target in targets {
        match build_stream_leg(pipeline, shared, &mixer, target) {
            Ok(leg) => {
                legs.insert(target.clone(), leg);
            }
            Err(reason) => {
                tracing::warn!(%target, %reason, "an audio stream could not be tapped; skipping it");
            }
        }
    }
    Ok(AudioMixState {
        skeleton,
        mixer,
        legs,
    })
}

/// One application leg, linked into the mixer and playing: the target's
/// capture source (pipewiresrc on Linux, process-loopback wasapi2src on
/// Windows), normalized to the mix format. A leg that fails is discarded
/// whole.
fn build_stream_leg(
    pipeline: &gst::Pipeline,
    shared: &Shared,
    mixer: &gst::Element,
    target: &str,
) -> Result<Vec<gst::Element>, String> {
    let source = application_source(target)?;
    let convert = make_audio("audioconvert")?;
    let resample = make_audio("audioresample")?;
    let caps = gst::ElementFactory::make("capsfilter")
        .property("caps", mix_caps())
        .build()
        .map_err(|error| error.to_string())?;
    let leg = vec![source, convert, resample, caps];
    let result = (|| {
        pipeline.add_many(&leg).map_err(|error| error.to_string())?;
        gst::Element::link_many(&leg).map_err(|error| error.to_string())?;
        leg[leg.len() - 1]
            .link(mixer)
            .map_err(|error| error.to_string())?;
        for element in leg.iter().rev() {
            element
                .sync_state_with_parent()
                .map_err(|error| error.to_string())?;
        }
        Ok(())
    })();
    if let Err(reason) = result {
        if let Some(peer) = leg[leg.len() - 1]
            .static_pad("src")
            .and_then(|pad| pad.peer())
        {
            let _ = leg[leg.len() - 1]
                .static_pad("src")
                .expect("capsfilter has a src pad")
                .unlink(&peer);
            mixer.release_request_pad(&peer);
        }
        discard_elements(shared, pipeline, &leg);
        return Err(reason);
    }
    Ok(leg)
}

/// Everything the presenter hears.
#[cfg(not(windows))]
fn system_audio_source() -> Result<gst::Element, String> {
    // "@DEFAULT_MONITOR@" resolves server-side to the monitor of the
    // current default output, following device switches.
    gst::ElementFactory::make("pulsesrc")
        .property("device", "@DEFAULT_MONITOR@")
        .build()
        .map_err(|error| error.to_string())
}

/// Everything the presenter hears: WASAPI loopback of the default output.
/// With no device named, the element follows default-device switches.
#[cfg(windows)]
fn system_audio_source() -> Result<gst::Element, String> {
    gst::ElementFactory::make("wasapi2src")
        .property("loopback", true)
        .property("low-latency", true)
        .build()
        .map_err(|_| "the audio component `wasapi2src` is unavailable".to_owned())
}

#[cfg(not(windows))]
pub(super) fn application_source(target_object: &str) -> Result<gst::Element, String> {
    gst::ElementFactory::make("pipewiresrc")
        .property("target-object", target_object)
        .property("do-timestamp", true)
        .build()
        .map_err(|_| "the audio component `pipewiresrc` is unavailable".to_owned())
}

/// On Windows a target is a process id, captured with process loopback. The
/// capture takes the process's whole tree (its children too), which is why
/// the caller's exclusion policy checks trees before naming a target.
#[cfg(windows)]
pub(super) fn application_source(target_object: &str) -> Result<gst::Element, String> {
    let process: u32 = target_object
        .parse()
        .map_err(|_| format!("`{target_object}` is not a process id"))?;
    gst::ElementFactory::make("wasapi2src")
        .property("loopback", true)
        .property_from_str("loopback-mode", "include-process-tree")
        .property("loopback-target-pid", process)
        .property("low-latency", true)
        .build()
        .map_err(|_| "the audio component `wasapi2src` is unavailable".to_owned())
}

/// Measure the strongest short RMS window from the selected inputs. Local
/// only, no sound output, media retention, video capture or network peers.
pub fn check_audio_inputs(
    audio: AudioCapture,
    cancelled: impl Fn() -> bool,
) -> Result<i16, String> {
    crate::playback::ensure_gstreamer().map_err(|err| err.to_string())?;
    let sources = match audio {
        AudioCapture::Disabled => vec![],
        AudioCapture::SystemMix => vec![system_audio_source()?],
        AudioCapture::Streams { targets } => targets
            .iter()
            .map(|target| application_source(target))
            .collect::<Result<Vec<_>, _>>()?,
    };
    measure_inputs(sources, cancelled, Duration::from_secs(2))
}

fn measure_inputs(
    sources: Vec<gst::Element>,
    cancelled: impl Fn() -> bool,
    duration: Duration,
) -> Result<i16, String> {
    if sources.is_empty() || cancelled() {
        return Err("No audio sources available.".into());
    }
    let pipeline = gst::Pipeline::new();
    let peak = Arc::new(std::sync::atomic::AtomicI16::new(i16::MIN));
    for source in sources {
        let filter = make_audio("capsfilter")?;
        filter.set_property(
            "caps",
            gst::Caps::builder("audio/x-raw")
                .field("format", "S16LE")
                .build(),
        );
        let level = peak.clone();
        filter
            .static_pad("src")
            .expect("capsfilter source")
            .add_probe(gst::PadProbeType::BUFFER, move |_, info| {
                if let Some(buffer) = info.buffer()
                    && let Ok(map) = buffer.map_readable()
                {
                    level.fetch_max(pcm_dbfs(map.as_slice()), Ordering::Relaxed);
                }
                gst::PadProbeReturn::Ok
            });
        let sink = make_audio("fakesink")?;
        sink.set_property("sync", false);
        sink.set_property("async", false);
        let chain = [source, make_audio("audioconvert")?, filter, sink];
        pipeline.add_many(&chain).map_err(|e| e.to_string())?;
        gst::Element::link_many(&chain).map_err(|e| e.to_string())?;
    }
    let bus = pipeline.bus().expect("pipeline bus");
    let result = (|| {
        pipeline
            .set_state(gst::State::Playing)
            .map_err(|e| e.to_string())?;
        let start = Instant::now();
        while start.elapsed() < duration && !cancelled() {
            if bus
                .timed_pop_filtered(
                    gst::ClockTime::from_mseconds(50),
                    &[gst::MessageType::Error],
                )
                .is_some()
            {
                return Err("Audio input failed.".to_owned());
            }
        }
        let level = peak.load(Ordering::Relaxed);
        if level == i16::MIN {
            return Err("No samples received.".into());
        }
        Ok(level)
    })();
    let _ = pipeline.set_state(gst::State::Null);
    result
}

#[test]
fn sound_check_measures_a_synthetic_tone_without_a_playback_device() {
    crate::playback::ensure_gstreamer().unwrap();
    let source = make_audio("audiotestsrc").unwrap();
    source.set_property("is-live", true);
    assert!(measure_inputs(vec![source], || false, Duration::from_millis(350)).unwrap() > -30);
    assert!(measure_inputs(vec![], || false, Duration::ZERO).is_err());
}

#[cfg(test)]
mod audio_quality;

/// The default capture ceiling, matching the web client's default.
const DEFAULT_CAPTURE_CEILING: (i64, i64) = (2_560, 1_440);

/// Largest even-dimensioned size inside `ceiling` that preserves the source's
/// aspect ratio; sources already inside the ceiling keep their native size.
/// Even dimensions are required by the encoders' chroma subsampling.
pub(crate) fn fit_within_capture_ceiling(
    width: i32,
    height: i32,
    ceiling: (i64, i64),
) -> (i32, i32) {
    let (max_width, max_height) = ceiling;
    let width = i64::from(width.max(2));
    let height = i64::from(height.max(2));
    let (scaled_width, scaled_height) = if width <= max_width && height <= max_height {
        (width, height)
    } else {
        let height_at_max_width = (height * max_width + width / 2) / width;
        if height_at_max_width <= max_height {
            (max_width, height_at_max_width)
        } else {
            ((width * max_height + height / 2) / height, max_height)
        }
    };
    (
        (scaled_width & !1).max(2) as i32,
        (scaled_height & !1).max(2) as i32,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sharing_needs_a_capture_and_one_encoder_that_calls_use() {
        let without = |missing: &[&str]| missing_in_call(|element| !missing.contains(&element));
        assert_eq!(without(&[]), None);
        assert_eq!(without(&["vp8enc"]), None, "hardware can do it");
        assert_eq!(without(&["nvav1enc", "vp9enc"]), None);
        assert_eq!(without(&["rtpvp8pay", "nvav1enc"]), Some("rtpvp8pay"));
        assert_eq!(
            without(&[SCREEN_SOURCE, "vp8enc", "nvav1enc"]),
            Some(SCREEN_SOURCE)
        );
        // The driver of a graphics card is not started for nothing.
        let part = missing_in_call(|element| {
            assert_ne!(element, "nvav1enc");
            true
        });
        assert_eq!(part, None);
        let part = |element| match SharingGap::at(element) {
            SharingGap::Missing(part, _) => part,
            gap => panic!("{gap:?} on a computer that runs these tests"),
        };
        assert_eq!(part(SCREEN_SOURCE), SharingPart::Capture);
        assert_eq!(part("rtpvp8pay"), SharingPart::Encoder);
    }

    /// `vp9enc` looks 25 pictures ahead by itself: a share almost a second late.
    #[test]
    fn a_software_encoder_holds_no_picture_back() {
        crate::ensure_gstreamer().unwrap();
        for codec in [VideoCodec::Vp8, VideoCodec::Vp9] {
            if !codec.is_available() {
                continue;
            }
            let (chain, encoder) = codec.build_encode(2_000, 96).unwrap();
            let source = gst::ElementFactory::make("videotestsrc")
                .property("num-buffers", 10i32)
                .build()
                .unwrap();
            let sink = gst::ElementFactory::make("fakesink").build().unwrap();
            let elements: Vec<_> = std::iter::once(source).chain(chain).chain([sink]).collect();
            let pipeline = gst::Pipeline::new();
            pipeline.add_many(&elements).unwrap();
            gst::Element::link_many(&elements).unwrap();
            let encoded = Arc::new(AtomicU32::new(0));
            let count = Arc::clone(&encoded);
            encoder
                .static_pad("src")
                .unwrap()
                .add_probe(gst::PadProbeType::BUFFER, move |_, _| {
                    count.fetch_add(1, Ordering::Relaxed);
                    gst::PadProbeReturn::Ok
                });
            // The end makes it hand out whatever it kept, so count before.
            let (ended, before_the_end) = std::sync::mpsc::channel();
            encoder.static_pad("sink").unwrap().add_probe(
                gst::PadProbeType::EVENT_DOWNSTREAM,
                move |_, info| {
                    if info
                        .event()
                        .is_some_and(|event| event.type_() == gst::EventType::Eos)
                    {
                        let _ = ended.send(encoded.load(Ordering::Relaxed));
                    }
                    gst::PadProbeReturn::Ok
                },
            );
            pipeline.set_state(gst::State::Playing).unwrap();
            let encoded = before_the_end.recv_timeout(Duration::from_secs(10));
            pipeline.set_state(gst::State::Null).unwrap();
            assert_eq!(encoded, Ok(10), "{codec:?}");
        }
    }

    #[cfg(windows)]
    #[test]
    fn disconnected_display_reports_which_capture_to_park() {
        let loss = capture_lost("capture-17", crate::capture::CaptureTarget::Display(0));
        assert_eq!(
            loss,
            BroadcastEvent::CaptureLost {
                source_id: "capture-17".to_owned(),
                message: "The shared display disconnected.",
            }
        );
    }

    use crate::playback::{Playback, PlaybackConfig, PlaybackEvent};
    use clarity_protocol::IceConfiguration;

    #[test]
    fn scales_common_sources_into_the_ceiling() {
        let fit =
            |width, height| fit_within_capture_ceiling(width, height, DEFAULT_CAPTURE_CEILING);
        // 4K scales to the ceiling.
        assert_eq!(fit(3840, 2160), (2560, 1440));
        // 16:10 is limited by height, preserving aspect.
        assert_eq!(fit(2560, 1600), (2304, 1440));
        // Ultrawide is limited by width, preserving aspect.
        assert_eq!(fit(5120, 1440), (2560, 720));
        // Sources inside the ceiling keep their native size.
        assert_eq!(fit(1920, 1080), (1920, 1080));
        // A tall window (portrait) is limited by height.
        assert_eq!(fit(1200, 2000), (864, 1440));
        // Odd dimensions are evened for chroma subsampling.
        assert_eq!(fit(1921, 1081), (1920, 1080));
        // Degenerate sizes stay valid.
        assert_eq!(fit(1, 1), (2, 2));
    }

    /// So few lines suggest BT.601 to GStreamer. No browser expects that of a screen.
    #[test]
    fn a_small_share_goes_out_in_the_colors_that_browsers_expect() {
        crate::ensure_gstreamer().unwrap();
        let pipeline = gst::parse::launch(
            "videotestsrc name=screen num-buffers=5 ! video/x-raw,format=BGRA,width=320,height=240 \
             ! videoconvert ! videoscale ! capsfilter name=normalize ! fakesink async=false",
        );
        let pipeline = pipeline.unwrap().downcast::<gst::Pipeline>().unwrap();
        let [screen, normalize] =
            ["screen", "normalize"].map(|name| pipeline.by_name(name).unwrap());
        wire_caps_notify(&[screen], &normalize, "NV12", DEFAULT_CAPTURE_CEILING, 30).unwrap();
        pipeline.set_state(gst::State::Playing).unwrap();
        let end = pipeline.bus().unwrap().timed_pop_filtered(
            gst::ClockTime::from_seconds(10),
            &[gst::MessageType::Error, gst::MessageType::Eos],
        );
        let caps = normalize.static_pad("src").unwrap().current_caps();
        pipeline.set_state(gst::State::Null).unwrap();
        assert_eq!(end.unwrap().type_(), gst::MessageType::Eos);
        let caps = caps.unwrap();
        let format = caps.structure(0).unwrap();
        assert_eq!(format.get::<i32>("height"), Ok(240));
        assert_eq!(format.get::<&str>("colorimetry"), Ok("bt709"));
    }

    #[test]
    fn honours_a_configured_ceiling() {
        // A 1440p capture scales into a 1080p ceiling, preserving aspect.
        assert_eq!(
            fit_within_capture_ceiling(2560, 1440, (1920, 1080)),
            (1920, 1080)
        );
        // A source inside the configured ceiling keeps its native size.
        assert_eq!(
            fit_within_capture_ceiling(1280, 720, (1920, 1080)),
            (1280, 720)
        );
    }

    #[test]
    fn chat_send_budget_includes_the_pending_payload() {
        let payload_bytes =
            u64::try_from(CHAT_MAX_PAYLOAD_BYTES).expect("chat payload limit fits u64");
        assert!(chat_send_fits_buffer(
            CHAT_MAX_BUFFERED_BYTES - payload_bytes,
            CHAT_MAX_PAYLOAD_BYTES,
        ));
        assert!(!chat_send_fits_buffer(
            CHAT_MAX_BUFFERED_BYTES - payload_bytes + 1,
            CHAT_MAX_PAYLOAD_BYTES,
        ));
        assert!(!chat_send_fits_buffer(CHAT_MAX_BUFFERED_BYTES + 1, 0));
    }

    #[test]
    fn failed_source_activation_restores_the_previous_head() {
        if crate::playback::ensure_gstreamer().is_err() {
            return;
        }
        let make = |name| {
            gst::ElementFactory::make(name)
                .build()
                .unwrap_or_else(|_| panic!("{name} is available"))
        };
        let pipeline = gst::Pipeline::new();
        let old_head = vec![make("audiotestsrc"), make("capsfilter")];
        let new_head = vec![make("videotestsrc"), make("capsfilter")];
        let tail = make("audioconvert");
        let sink = make("fakesink");
        pipeline
            .add_many([
                &old_head[0],
                &old_head[1],
                &new_head[0],
                &new_head[1],
                &tail,
                &sink,
            ])
            .expect("add test elements");
        gst::Element::link_many(&old_head).expect("link old head");
        gst::Element::link_many(&new_head).expect("link new head");
        old_head[1]
            .link(&tail)
            .expect("link old head to audio tail");
        tail.link(&sink).expect("link audio tail");

        old_head[1].unlink(&tail);
        gst::Element::unlink_many(&old_head);
        pipeline.remove_many(&old_head).expect("detach old head");

        assert!(activate_source_head(&pipeline, &tail, &old_head, &new_head).is_err());
        assert!(old_head.iter().all(|element| element.parent().is_some()));
        assert!(new_head.iter().all(|element| element.parent().is_none()));
        assert_eq!(
            old_head[1].static_pad("src").and_then(|pad| pad.peer()),
            tail.static_pad("sink")
        );
    }

    fn awaiting(again: bool, restart: bool, superseded: u32) -> OfferPacing {
        OfferPacing::Awaiting {
            again,
            restart,
            superseded,
        }
    }

    #[test]
    fn a_request_while_stable_creates_an_offer() {
        let mut pacing = OfferPacing::Stable;
        assert_eq!(pacing.on_request(false), OfferRequest::Create);
        assert_eq!(pacing, awaiting(false, false, 0));
    }

    #[test]
    fn requests_while_an_offer_is_outstanding_fold_into_one_follow_up() {
        let mut pacing = OfferPacing::Stable;
        pacing.on_request(false);
        assert_eq!(pacing.on_request(false), OfferRequest::Fold);
        assert_eq!(pacing.on_request(false), OfferRequest::Fold);
        assert_eq!(pacing, awaiting(true, false, 0));
        assert!(pacing.on_settled(), "one follow-up round runs");
        assert_eq!(pacing, OfferPacing::Stable);
        pacing.on_request(false);
        assert!(!pacing.on_settled(), "nothing was folded into this round");
    }

    #[test]
    fn an_ice_restart_is_never_held_back() {
        let mut pacing = OfferPacing::Stable;
        pacing.on_request(false);
        pacing.on_request(false);
        assert_eq!(pacing.on_request(true), OfferRequest::Create);
        // The restart offer reflects everything requested so far.
        assert_eq!(pacing, awaiting(false, true, 1));
        assert_eq!(pacing.on_request(true), OfferRequest::Create);
        assert_eq!(pacing, awaiting(false, true, 2));
    }

    /// The bug: a restart issued while an offer was outstanding, and the
    /// superseded offer's answer arriving first, used to settle pacing and
    /// be applied against the restart offer, so the restart's own answer
    /// then failed.
    #[test]
    fn an_answer_to_an_offer_a_restart_superseded_is_dropped() {
        let mut pacing = OfferPacing::Stable;
        pacing.on_request(false);
        pacing.on_request(true);
        assert_eq!(pacing.on_answer(true), AnswerVerdict::Superseded);
        assert_eq!(
            pacing,
            awaiting(false, true, 0),
            "still awaiting the restart"
        );
        // A browser's restart answer carries fresh credentials.
        assert_eq!(pacing.on_answer(false), AnswerVerdict::Apply);
        assert!(!pacing.on_settled());
        assert_eq!(pacing, OfferPacing::Stable);
    }

    #[test]
    fn a_native_viewers_restart_answer_applies_once_the_superseded_one_is_dropped() {
        // webrtcbin answers a restart with its existing credentials, so only
        // the order tells the two answers apart.
        let mut pacing = OfferPacing::Stable;
        pacing.on_request(false);
        pacing.on_request(true);
        assert_eq!(pacing.on_answer(true), AnswerVerdict::Superseded);
        assert_eq!(pacing.on_answer(true), AnswerVerdict::Apply);
    }

    #[test]
    fn an_answer_with_fresh_credentials_is_never_dropped() {
        // A viewer that coalesced both offers answers only the restart.
        let mut pacing = OfferPacing::Stable;
        pacing.on_request(false);
        pacing.on_request(true);
        assert_eq!(pacing.on_answer(false), AnswerVerdict::Apply);
        assert!(!pacing.on_settled());
        assert_eq!(pacing, OfferPacing::Stable);
    }

    #[test]
    fn without_a_superseded_offer_no_answer_is_dropped() {
        // A restart from a settled connection has nothing to supersede, so
        // even an answer reusing its credentials is the restart's own.
        let mut pacing = OfferPacing::Stable;
        pacing.on_request(true);
        assert_eq!(pacing.on_answer(true), AnswerVerdict::Apply);
        // Nor does a plain offer ever drop an answer.
        let mut pacing = OfferPacing::Stable;
        pacing.on_request(false);
        assert_eq!(pacing.on_answer(true), AnswerVerdict::Apply);
    }

    #[test]
    fn a_failed_offer_lets_the_next_request_through() {
        let mut pacing = OfferPacing::Stable;
        pacing.on_request(false);
        pacing.on_request(false);
        pacing.on_offer_failed();
        assert_eq!(pacing, OfferPacing::Stable);
        assert_eq!(pacing.on_request(false), OfferRequest::Create);
    }

    #[test]
    fn a_failed_restart_offer_leaves_the_superseded_offer_outstanding() {
        let mut pacing = OfferPacing::Stable;
        pacing.on_request(false);
        pacing.on_request(false);
        pacing.on_request(true);
        pacing.on_offer_failed();
        // The older offer is the local description again; whether it
        // restarted is not tracked, so its answer is never dropped.
        assert_eq!(pacing, awaiting(false, false, 0));
        assert_eq!(pacing.on_answer(true), AnswerVerdict::Apply);
    }

    #[test]
    fn every_settled_answer_closes_the_round() {
        // Applied, rejected, or unreadable: the shell settles each the same
        // way, so pacing can never wait on an answer that will not come.
        let mut pacing = awaiting(true, true, 3);
        assert!(pacing.on_settled());
        assert_eq!(pacing, OfferPacing::Stable);
        assert!(!pacing.on_settled(), "a stray settle is harmless");
    }

    #[test]
    fn a_retired_connection_creates_no_offer_and_emits_nothing() {
        let (events, mut received) = mpsc::unbounded_channel();
        let incarnation = Incarnation::new(LIVE);
        let candidate = |incarnation: &Incarnation| BroadcastEvent::IceCandidate {
            peer_id: incarnation.peer_id.clone(),
            candidate: "candidate:1 1 udp 1 127.0.0.1 9 typ host".into(),
            sdp_m_line_index: 0,
        };
        assert!(incarnation.emit(&events, candidate(&incarnation)));
        incarnation.retire();
        assert!(!incarnation.emit(&events, candidate(&incarnation)));
        assert!(!incarnation.request_offer(false));
        assert!(!incarnation.request_offer(true), "not even a restart");
        assert!(received.try_recv().is_ok());
        assert!(
            received.try_recv().is_err(),
            "the retired event was dropped"
        );
    }

    /// The bug: pacing was keyed by viewer id, so a retired connection's late
    /// negotiation re-created the entry its removal had cleared, and the
    /// rebuilt connection inherited an outstanding offer and never sent its
    /// own.
    #[test]
    fn a_rebuilt_connection_does_not_inherit_its_predecessors_pacing() {
        let retired = Incarnation::new(LIVE);
        assert!(retired.request_offer(false));
        retired.retire();
        let rebuilt = Incarnation::new(LIVE);
        // The retired bin's late renegotiation and late answer.
        assert!(!retired.request_offer(false));
        assert!(!retired.answer_settled());
        assert!(rebuilt.request_offer(false), "the rebuilt offer goes out");
        assert_eq!(
            *rebuilt.pacing.lock().expect("offer pacing lock"),
            awaiting(false, false, 0)
        );
    }

    #[test]
    fn candidates_queue_until_an_answer_applies() {
        let incarnation = Incarnation::new(LIVE);
        assert_eq!(incarnation.accept_candidate(0, "first"), None);
        assert_eq!(incarnation.accept_candidate(0, "second"), None);
        assert_eq!(
            incarnation.remote_description_applied(),
            vec![(0, "first".to_owned()), (0, "second".to_owned())]
        );
        assert_eq!(
            incarnation.accept_candidate(0, "third"),
            Some((0, "third".to_owned())),
            "after the answer, candidates go straight in"
        );
        assert!(incarnation.remote_description_applied().is_empty());
    }

    #[test]
    fn the_candidate_queue_is_bounded_and_keeps_the_newest() {
        let mut queue = CandidateQueue::default();
        for index in 0..MAX_QUEUED_CANDIDATES + 5 {
            assert_eq!(queue.accept(0, index.to_string()), None);
        }
        let drained = queue.drain();
        assert_eq!(drained.len(), MAX_QUEUED_CANDIDATES);
        assert_eq!(drained[0].1, "5", "the oldest went first");
    }

    #[test]
    fn pause_applies_only_to_a_live_share() {
        assert_eq!(Share::Live.on(ShareEvent::Pause), Share::Paused);
        assert_eq!(Share::Paused.on(ShareEvent::Resume), Share::Live);
        assert_eq!(Share::Paused.on(ShareEvent::Pause), Share::Paused);
        assert_eq!(Share::Live.on(ShareEvent::Resume), Share::Live);
        // The idle placeholder always flows.
        assert_eq!(Share::Idle.on(ShareEvent::Pause), Share::Idle);
        assert_eq!(Share::Idle.on(ShareEvent::Resume), Share::Idle);
        assert!(Share::Paused.drops());
        assert!(!Share::Live.drops());
        assert!(!Share::Idle.drops());
    }

    /// The illegal state this removes: stopping a paused share left the
    /// valves dropping the idle placeholder, and going live from there kept
    /// every viewer dark while the room announced a live share.
    #[test]
    fn parking_a_paused_share_clears_the_pause() {
        let stopped = Share::Paused.on(ShareEvent::Idled);
        assert_eq!(stopped, Share::Idle);
        assert!(
            !stopped.drops(),
            "the placeholder flows after a paused stop"
        );
        assert_eq!(Share::Idle.on(ShareEvent::NewSource), Share::Live);
        assert_eq!(Share::Live.on(ShareEvent::Idled), Share::Idle);
        assert_eq!(Share::of(&SourceConfig::Idle), Share::Idle);
    }

    /// Switching windows while paused must not show the new window, not even
    /// for the instant before the caller re-applies the pause.
    #[test]
    fn a_new_source_keeps_a_pause() {
        let switched = Share::Paused.on(ShareEvent::NewSource);
        assert_eq!(switched, Share::Paused);
        assert!(switched.drops(), "the new source stays dark while paused");
        assert_eq!(Share::Live.on(ShareEvent::NewSource), Share::Live);
        assert_eq!(switched.on(ShareEvent::Resume), Share::Live);
    }

    #[test]
    fn only_an_attached_branch_reports_a_codec() {
        assert_eq!(VideoBranch::Pending.codec(), None);
        assert_eq!(
            VideoBranch::Unavailable {
                reason: "the answer accepted no offered video codec".into(),
                sink_pad: None,
            }
            .codec(),
            None
        );
    }

    #[test]
    fn ice_credentials_are_read_from_the_session_or_the_first_m_line() {
        if crate::playback::ensure_gstreamer().is_err() {
            return;
        }
        let parse = |sdp: &str| {
            gst_sdp::SDPMessage::parse_buffer(sdp.as_bytes()).expect("the description parses")
        };
        let media_level = parse(
            "v=0\r\no=- 0 0 IN IP4 127.0.0.1\r\ns=-\r\nt=0 0\r\n\
             m=video 9 UDP/TLS/RTP/SAVPF 96\r\na=ice-ufrag:media\r\n\
             m=audio 9 UDP/TLS/RTP/SAVPF 111\r\na=ice-ufrag:other\r\n",
        );
        assert_eq!(ice_ufrag(&media_level), Some("media"));
        let session_level = parse(
            "v=0\r\no=- 0 0 IN IP4 127.0.0.1\r\ns=-\r\nt=0 0\r\na=ice-ufrag:session\r\n\
             m=video 9 UDP/TLS/RTP/SAVPF 96\r\na=ice-ufrag:media\r\n",
        );
        assert_eq!(ice_ufrag(&session_level), Some("session"));
        let none = parse("v=0\r\no=- 0 0 IN IP4 127.0.0.1\r\ns=-\r\nt=0 0\r\n");
        assert_eq!(ice_ufrag(&none), None);
    }

    const LIVE: &str = "viewer-live";
    const DEAD: &str = "viewer-dead";

    fn empty_ice() -> IceConfiguration {
        IceConfiguration {
            expires_at: "2026-01-01T00:00:00Z".into(),
            ice_servers: vec![],
        }
    }

    fn synthetic_config() -> BroadcastConfig {
        BroadcastConfig {
            source: SourceConfig::Synthetic(SyntheticSource {
                width: 320,
                height: 240,
                frame_rate: 15,
            }),
            audio: AudioCapture::Disabled,
            video_codecs: vec![VideoCodecId::Vp8],
            frame_rate: 30,
            ice: empty_ice(),
            force_relay: false,
            preview_frames: None,
            capture_ceiling: None,
        }
    }

    /// The bug this contains: a viewer's browser tab closing kills its SCTP
    /// association, the error reaches the bus from inside that viewer's
    /// `webrtcbin`, and the whole broadcast used to end for everyone. Media
    /// flows to a healthy viewer, a second viewer's connection posts a fatal
    /// error from inside its bin, and the broadcast must surface that
    /// viewer's failure while the healthy viewer keeps receiving.
    #[tokio::test]
    async fn an_error_inside_one_viewers_connection_fails_that_viewer_alone() {
        let (broadcast, mut events) = match Broadcast::start(synthetic_config()) {
            Ok(started) => started,
            // A machine without the media runtime cannot run this test.
            Err(_) => return,
        };
        let settings = EncoderSettings {
            bitrate_kbps: 500,
            adaptive: false,
        };
        broadcast
            .add_viewer(LIVE, settings)
            .expect("the healthy viewer builds");
        broadcast
            .add_viewer(DEAD, settings)
            .expect("the dying viewer builds");
        let (playback, mut playback_events) = Playback::start(PlaybackConfig {
            frames: None,
            native: None,
            audio_samples: None,
            ice: empty_ice(),
            force_relay: false,
        })
        .expect("playback starts");

        // Negotiate the healthy viewer only; the dying viewer's offers go
        // unanswered, like a browser that joined and then went away.
        let deadline = tokio::time::Instant::now() + Duration::from_secs(30);
        let mut media = false;
        while !media {
            tokio::select! {
                _ = tokio::time::sleep_until(deadline) => panic!("media did not flow"),
                event = events.recv() => match event.expect("broadcast stays alive") {
                    BroadcastEvent::Offer { peer_id, sdp, .. } if peer_id == LIVE => {
                        playback.accept_offer(&sdp).expect("offer applies");
                    }
                    BroadcastEvent::IceCandidate { peer_id, candidate, sdp_m_line_index }
                        if peer_id == LIVE =>
                    {
                        assert_eq!(candidate.split_whitespace().nth(4), Some("127.0.0.1"));
                        playback.add_remote_candidate(sdp_m_line_index, &candidate);
                    }
                    BroadcastEvent::Ended { reason } => panic!("broadcast ended: {reason}"),
                    _ => {}
                },
                event = playback_events.recv() => match event.expect("playback stays alive") {
                    PlaybackEvent::Answer { sdp } => {
                        broadcast.accept_answer(LIVE, &sdp).expect("answer applies");
                    }
                    PlaybackEvent::IceCandidate { candidate, sdp_m_line_index } => {
                        assert_eq!(candidate.split_whitespace().nth(4), Some("127.0.0.1"));
                        broadcast.add_remote_candidate(LIVE, sdp_m_line_index, &candidate);
                    }
                    PlaybackEvent::Stats(stats) if stats.bitrate_kbps.unwrap_or(0) > 0 => {
                        media = true;
                    }
                    PlaybackEvent::Ended { reason } => panic!("playback ended: {reason}"),
                    _ => {}
                },
            }
        }

        // Fail the dying viewer from inside its connection bin, where the
        // SCTP association errors when the peer vanishes.
        let source = {
            let viewers = broadcast.shared.viewers.lock().expect("viewer lock");
            let webrtc = viewers
                .get(DEAD)
                .expect("the dying viewer exists")
                .webrtc
                .clone();
            drop(viewers);
            webrtc
                .downcast_ref::<gst::Bin>()
                .and_then(|bin| bin.children().into_iter().next())
                .unwrap_or(webrtc)
        };
        gst::element_error!(
            source,
            gst::ResourceError::Write,
            ("simulated: SCTP association went into error state")
        );

        // The broadcast reports the failure as that viewer's, stays alive,
        // and keeps delivering to the healthy viewer.
        let deadline = tokio::time::Instant::now() + Duration::from_secs(30);
        let mut failed = false;
        let mut stats_after_failure = 0;
        while !(failed && stats_after_failure >= 2) {
            tokio::select! {
                _ = tokio::time::sleep_until(deadline) => {
                    panic!(
                        "the failure was not contained (failed: {failed}, stats after: {stats_after_failure})"
                    );
                }
                event = events.recv() => match event.expect("broadcast stays alive") {
                    BroadcastEvent::ViewerConnection {
                        peer_id,
                        state: ConnectionState::Failed,
                    } if peer_id == DEAD => failed = true,
                    BroadcastEvent::Ended { reason } => {
                        panic!("one viewer's death ended the broadcast: {reason}");
                    }
                    _ => {}
                },
                event = playback_events.recv() => match event.expect("playback stays alive") {
                    PlaybackEvent::Stats(stats)
                        if failed && stats.bitrate_kbps.unwrap_or(0) > 0 =>
                    {
                        stats_after_failure += 1;
                    }
                    PlaybackEvent::Ended { reason } => {
                        panic!("the healthy viewer's playback ended: {reason}");
                    }
                    _ => {}
                },
            }
        }
        assert!(
            !broadcast
                .shared
                .viewers
                .lock()
                .expect("viewer lock")
                .contains_key(DEAD),
            "the failed viewer's entry is removed"
        );

        broadcast.close();
        playback.close();
        assert!(
            crate::teardown::drain_teardowns(Duration::from_secs(30)),
            "media teardown completed before process exit"
        );
    }

    /// An error owned by no viewer — here from the shared tee — still ends
    /// the broadcast for everyone, exactly as before.
    #[tokio::test]
    async fn an_error_outside_any_viewer_ends_the_broadcast() {
        let (broadcast, mut events) = match Broadcast::start(synthetic_config()) {
            Ok(started) => started,
            Err(_) => return,
        };
        broadcast
            .add_viewer(
                LIVE,
                EncoderSettings {
                    bitrate_kbps: 500,
                    adaptive: false,
                },
            )
            .expect("viewer builds");
        gst::element_error!(
            broadcast.tee,
            gst::ResourceError::Write,
            ("simulated: shared pipeline failure")
        );
        let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        loop {
            tokio::select! {
                _ = tokio::time::sleep_until(deadline) => panic!("the broadcast did not end"),
                event = events.recv() => {
                    if let Some(BroadcastEvent::Ended { .. }) = event {
                        break;
                    }
                }
            }
        }
        broadcast.close();
        assert!(
            crate::teardown::drain_teardowns(Duration::from_secs(30)),
            "media teardown completed before process exit"
        );
    }

    const SETTINGS: EncoderSettings = EncoderSettings {
        bitrate_kbps: 500,
        adaptive: false,
    };

    /// The current connection for `peer_id`: its incarnation and `webrtcbin`.
    fn connection(broadcast: &Broadcast, peer_id: &str) -> (Arc<Incarnation>, gst::Element) {
        let viewers = broadcast.shared.viewers.lock().expect("viewer lock");
        let entry = viewers.get(peer_id).expect("the viewer exists");
        (Arc::clone(&entry.incarnation), entry.webrtc.clone())
    }

    fn attached_video(broadcast: &Broadcast, peer_id: &str) -> Option<AttachedVideo> {
        let viewers = broadcast.shared.viewers.lock().expect("viewer lock");
        match &viewers.get(peer_id)?.video {
            VideoBranch::Attached(attached) => Some(attached.clone()),
            VideoBranch::Pending | VideoBranch::Unavailable { .. } => None,
        }
    }

    fn video_state(broadcast: &Broadcast, peer_id: &str) -> &'static str {
        let viewers = broadcast.shared.viewers.lock().expect("viewer lock");
        viewers
            .get(peer_id)
            .expect("the viewer exists")
            .video
            .label()
    }

    #[cfg(windows)]
    #[test]
    fn installed_hdr_source_accepts_wgc_tone_mapping_without_capture() {
        gst::init().unwrap();
        if gst::ElementFactory::find(HDR_SOURCE).is_some() {
            gst::ElementFactory::make(HDR_SOURCE)
                .property_from_str("capture-api", "wgc")
                .property_from_str("tonemap", "reinhard")
                .build()
                .unwrap();
        }
    }

    fn audio_state(broadcast: &Broadcast) -> &'static str {
        broadcast
            .shared
            .audio
            .lock()
            .expect("audio lock")
            .head
            .label()
    }

    fn in_pipeline(broadcast: &Broadcast, element: &gst::Element) -> bool {
        element
            .parent()
            .is_some_and(|parent| &parent == broadcast.pipeline.upcast_ref::<gst::Object>())
    }

    /// Polls `done` until it holds, failing after ten seconds.
    async fn eventually(what: &str, mut done: impl FnMut() -> bool) {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        while !done() {
            assert!(
                tokio::time::Instant::now() < deadline,
                "{what} did not happen"
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    fn close_and_drain(broadcast: Broadcast) {
        broadcast.close();
        assert!(
            crate::teardown::drain_teardowns(Duration::from_secs(30)),
            "media teardown completed before process exit"
        );
    }

    /// The rebuild race at the media layer, in the order it bit: the viewer
    /// is removed, its retired `webrtcbin` asks to renegotiate, the same id
    /// is re-added, and the retired connection's offer then settles. The
    /// rebuilt connection used to inherit the outstanding offer and never
    /// send its own.
    #[tokio::test]
    async fn a_retired_connections_late_negotiation_leaves_the_rebuilt_offer_alone() {
        let Ok((broadcast, _events)) = Broadcast::start(synthetic_config()) else {
            return;
        };
        broadcast
            .add_viewer(LIVE, SETTINGS)
            .expect("the viewer builds");
        let (retired, retired_webrtc) = connection(&broadcast, LIVE);
        broadcast.remove_viewer(LIVE);
        negotiate(&retired_webrtc, &broadcast.shared, &retired, false);
        broadcast
            .add_viewer(LIVE, SETTINGS)
            .expect("the viewer rebuilds");
        let (rebuilt, rebuilt_webrtc) = connection(&broadcast, LIVE);
        assert!(!Arc::ptr_eq(&retired, &rebuilt));
        assert!(!retired.is_live());

        eventually("the rebuilt connection's offer", || {
            rebuilt_webrtc
                .property::<Option<gst_webrtc::WebRTCSessionDescription>>(
                    "pending-local-description",
                )
                .is_some()
        })
        .await;
        // GStreamer may already have fired on-negotiation-needed during
        // startup. Fold a request explicitly so both schedules have a
        // follow-up that the retired answer must leave intact.
        assert!(!rebuilt.request_offer(false));
        answer_settled(&retired_webrtc, &broadcast.shared, &retired);
        assert_eq!(
            *rebuilt.pacing.lock().expect("offer pacing lock"),
            awaiting(true, false, 0),
            "the rebuilt offer awaits its own answer"
        );
        close_and_drain(broadcast);
    }

    /// The bug: an attach failing after its elements joined the pipeline
    /// left them there, unattributed (so any error they posted ended the
    /// broadcast), still holding the connection's video pad that the next
    /// answer's attach requests.
    #[tokio::test]
    async fn a_failed_video_attach_leaves_nothing_behind_and_a_later_answer_attaches() {
        let Ok((broadcast, _events)) = Broadcast::start(synthetic_config()) else {
            return;
        };
        broadcast
            .add_viewer(LIVE, SETTINGS)
            .expect("the viewer builds");
        let (incarnation, webrtc) = connection(&broadcast, LIVE);
        let video_bytes_sent = {
            let viewers = broadcast.shared.viewers.lock().expect("viewer lock");
            Arc::clone(
                &viewers
                    .get(LIVE)
                    .expect("the viewer exists")
                    .video_bytes_sent,
            )
        };
        let children = broadcast.pipeline.children().len();

        // An encode chain that joins the pipeline, takes the connection's
        // video pad, and then cannot reach it: audio caps refuse RTP.
        let make = |name| {
            gst::ElementFactory::make(name)
                .build()
                .unwrap_or_else(|_| panic!("{name} is available"))
        };
        let convert = make("audioconvert");
        let unlinkable = vec![convert.clone(), make("capsfilter")];
        broadcast.attach_video_branch(
            &incarnation,
            &webrtc,
            (VideoCodec::Vp8, unlinkable.clone(), convert),
            video_bytes_sent,
        );
        assert_eq!(video_state(&broadcast, LIVE), "unavailable");
        assert_eq!(
            broadcast.pipeline.children().len(),
            children,
            "the failed attach left no element in the pipeline"
        );
        let kept = webrtc
            .static_pad("sink_0")
            .expect("the connection's video pad is kept for the next attach");
        assert!(!kept.is_linked());
        assert!(matches!(
            error_scope(&broadcast.shared, Some(unlinkable[0].upcast_ref())),
            ErrorScope::Dismantling
        ));

        broadcast.apply_negotiated_codec(&incarnation, &webrtc, 96, VideoCodec::Vp8);
        let attached = attached_video(&broadcast, LIVE).expect("the retry attaches");
        assert_eq!(attached.codec, VideoCodec::Vp8);
        assert_eq!(attached.sink_pad, kept, "the retry reused the kept pad");
        match error_scope(&broadcast.shared, Some(attached.encode[0].upcast_ref())) {
            ErrorScope::Viewer(owner) => assert!(Arc::ptr_eq(&owner, &incarnation)),
            _ => panic!("an attached encoder's error belongs to its viewer"),
        }
        close_and_drain(broadcast);
    }

    /// The bug: a codec swap that failed after removing the old chain left
    /// the entry describing an encoder that no longer existed, and its head
    /// stranded in the pipeline.
    #[tokio::test]
    async fn a_failed_codec_swap_detaches_the_branch_and_a_later_answer_reattaches() {
        let Ok((broadcast, _events)) = Broadcast::start(synthetic_config()) else {
            return;
        };
        broadcast
            .add_viewer(LIVE, SETTINGS)
            .expect("the viewer builds");
        let (incarnation, webrtc) = connection(&broadcast, LIVE);
        broadcast.apply_negotiated_codec(&incarnation, &webrtc, 96, VideoCodec::Vp8);
        let attached = attached_video(&broadcast, LIVE).expect("the branch attaches");

        // A replacement the valve cannot feed: audio elements refuse video.
        let make = |name| {
            gst::ElementFactory::make(name)
                .build()
                .unwrap_or_else(|_| panic!("{name} is available"))
        };
        let convert = make("audioconvert");
        let replacement = vec![convert.clone(), make("capsfilter")];
        broadcast.swap_encode_chain(
            &incarnation,
            attached.clone(),
            (VideoCodec::Vp9, replacement.clone(), convert),
        );
        assert_eq!(video_state(&broadcast, LIVE), "unavailable");
        assert!(
            broadcast
                .shared
                .viewers
                .lock()
                .expect("viewer lock")
                .get(LIVE)
                .is_some_and(|entry| entry
                    .rate_target
                    .lock()
                    .expect("rate lock")
                    .encoder
                    .is_none()),
            "rate control no longer drives a removed encoder"
        );
        let stranded: Vec<gst::Element> = [attached.queue.clone(), attached.valve.clone()]
            .into_iter()
            .chain(attached.encode.iter().cloned())
            .chain(replacement)
            .collect();
        eventually("the branch detaching", || {
            stranded
                .iter()
                .all(|element| !in_pipeline(&broadcast, element))
                && !attached.tee_pad.is_linked()
        })
        .await;
        assert!(
            !attached.sink_pad.is_linked(),
            "the connection's video pad is kept, unlinked"
        );
        assert!(matches!(
            error_scope(&broadcast.shared, Some(attached.valve.upcast_ref())),
            ErrorScope::Dismantling
        ));

        broadcast.apply_negotiated_codec(&incarnation, &webrtc, 96, VideoCodec::Vp8);
        let reattached = attached_video(&broadcast, LIVE).expect("a later answer attaches afresh");
        assert_eq!(reattached.sink_pad, attached.sink_pad);
        close_and_drain(broadcast);
    }

    /// Pause, idle, and valve commits stay consistent: a branch attached
    /// while paused starts paused, a viewer added while paused starts paused,
    /// and stopping the share opens every valve for the placeholder.
    #[tokio::test]
    async fn valves_follow_the_share_through_pause_attach_and_idle() {
        let mut config = synthetic_config();
        config.audio = AudioCapture::SystemMix;
        let Ok((broadcast, _events)) = Broadcast::start(config) else {
            return;
        };
        broadcast
            .add_viewer(LIVE, SETTINGS)
            .expect("the viewer builds");
        broadcast.pause();
        broadcast
            .add_viewer(DEAD, SETTINGS)
            .expect("the second viewer builds");
        let (incarnation, webrtc) = connection(&broadcast, LIVE);
        broadcast.apply_negotiated_codec(&incarnation, &webrtc, 96, VideoCodec::Vp8);
        let valves = |peer_id: &str| {
            let viewers = broadcast.shared.viewers.lock().expect("viewer lock");
            let entry = viewers.get(peer_id).expect("the viewer exists");
            let audio = entry
                .audio_valve
                .as_ref()
                .map(|valve| valve.property::<bool>("drop"));
            let video = match &entry.video {
                VideoBranch::Attached(attached) => Some(attached.valve.property::<bool>("drop")),
                VideoBranch::Pending | VideoBranch::Unavailable { .. } => None,
            };
            (audio, video)
        };
        assert_eq!(
            valves(LIVE),
            (Some(true), Some(true)),
            "attached while paused"
        );
        assert_eq!(valves(DEAD), (Some(true), None), "added while paused");

        broadcast.idle().expect("the share stops");
        assert_eq!(valves(LIVE), (Some(false), Some(false)));
        assert_eq!(valves(DEAD), (Some(false), None));
        broadcast.pause();
        assert_eq!(
            valves(LIVE),
            (Some(false), Some(false)),
            "the placeholder cannot be paused"
        );
        close_and_drain(broadcast);
    }

    #[test]
    fn outgoing_meter_measures_signed_interleaved_pcm_in_dbfs() {
        assert_eq!(pcm_dbfs(&[]), -96);
        assert_eq!(pcm_dbfs(&[0; 8]), -96);
        let stereo = [16384_i16, -16384].map(i16::to_le_bytes);
        assert_eq!(pcm_dbfs(stereo.as_flattened()), -6);
        assert_eq!(pcm_dbfs(&i16::MIN.to_le_bytes()), 0);
    }

    /// The bug: the plain capture head was not attributed like the mix's
    /// legs, so a monitor capture failing mid-share ended the broadcast
    /// despite the audio-downgrade contract.
    #[tokio::test]
    async fn an_audio_capture_error_downgrades_audio_instead_of_ending_the_broadcast() {
        let mut config = synthetic_config();
        config.audio = AudioCapture::SystemMix;
        let Ok((broadcast, mut events)) = Broadcast::start(config) else {
            return;
        };
        let source = match &broadcast.shared.audio.lock().expect("audio lock").head {
            AudioHead::Plain {
                source,
                kind: PlainAudio::Tone,
            } => source.clone(),
            _ => panic!("the synthetic source plays the development tone"),
        };
        gst::element_error!(
            source,
            gst::ResourceError::Read,
            ("simulated: the audio device vanished")
        );
        eventually("the audio head degrading", || {
            audio_state(&broadcast) == "degraded"
        })
        .await;
        assert!(matches!(
            broadcast.outgoing_audio(),
            OutgoingAudio::Unavailable(_)
        ));
        let ended = tokio::time::timeout(Duration::from_secs(1), async {
            while let Some(event) = events.recv().await {
                if let BroadcastEvent::Ended { reason } = event {
                    return reason;
                }
            }
            String::new()
        })
        .await;
        assert!(ended.is_err(), "the broadcast ended: {ended:?}");
        broadcast.recover_audio(Instant::now());
        assert_eq!(audio_state(&broadcast), "degraded");
        broadcast.recover_audio(Instant::now() + Duration::from_secs(11));
        assert_eq!(audio_state(&broadcast), "tone");
        assert!(!in_pipeline(&broadcast, &source));
        degrade_audio_head(&broadcast.shared, &source, "late error");
        assert_eq!(audio_state(&broadcast), "tone");

        broadcast
            .replace_source(SourceConfig::Synthetic(SyntheticSource {
                width: 320,
                height: 240,
                frame_rate: 15,
            }))
            .expect("the source swaps");
        assert_eq!(
            audio_state(&broadcast),
            "tone",
            "a source change rebuilds it"
        );
        assert!(!in_pipeline(&broadcast, &source));
        close_and_drain(broadcast);
    }

    #[tokio::test]
    async fn sound_that_is_held_back_ends_at_once_and_only_letting_go_brings_it_back() {
        let mut config = synthetic_config();
        config.audio = AudioCapture::SystemMix;
        let Ok((broadcast, _events)) = Broadcast::start(config) else {
            return;
        };
        let level = || {
            broadcast
                .shared
                .level
                .lock()
                .expect("meter lock")
                .map(|at| at.1)
        };
        let loud = || level().is_some_and(|level| level > -60);
        eventually("the tone playing", loud).await;

        broadcast.hold_audio(true);
        assert_eq!(audio_state(&broadcast), "silence");
        assert_eq!(broadcast.outgoing_audio(), OutgoingAudio::Off);
        eventually("silence for every viewer", || level() == Some(-96)).await;
        let another = synthetic_config().source;
        broadcast.replace_source(another).expect("the source swaps");
        broadcast.recover_audio(Instant::now() + Duration::from_secs(11));
        assert_eq!(
            audio_state(&broadcast),
            "silence",
            "a new source is held too"
        );

        broadcast.hold_audio(false);
        assert_eq!(audio_state(&broadcast), "tone");
        eventually("the tone coming back", loud).await;

        broadcast.idle().expect("the share stops");
        broadcast.hold_audio(true);
        broadcast.hold_audio(false);
        assert_eq!(audio_state(&broadcast), "silence", "nothing is shared");
        close_and_drain(broadcast);
    }
}
