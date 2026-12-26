//! What is done about packets that get lost on the way. A receiver asks for
//! them again, and most come before their picture has to be shown. When one
//! doesn't, the last good picture stays until a whole one comes.
//!
//! On a link that is too narrow, what is sent again gets lost as well, and takes
//! the room of everything next to it. So whoever sends has a limit, see
//! [`Again`]. The media server of calls has none, so there the receiver has one.
use std::collections::VecDeque;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use gstreamer::{self as gst, glib, prelude::*};
use gstreamer_sdp::SDPMessageRef;
use gstreamer_webrtc::{WebRTCKind, WebRTCRTPTransceiver};

use crate::{
    FrameSink,
    clip::frames::{Frames, PictureCodec},
};

/// Lets the viewer of a room ask for lost packets, from before its first offer
/// on. The sound waits as long as the pictures there, so it can be repaired, too.
pub(crate) fn ask_presenter(peer: &gst::Element) {
    ask_again(peer, &[WebRTCKind::Audio, WebRTCKind::Video], |_, _| true);
}

/// Lets the receiver of a call ask for lost packets of the sources that send
/// pictures, from before its first offer on. The queues of microphones are too
/// short for it.
pub(crate) fn ask_media_server(
    peer: &gst::Element,
    sends_pictures: impl Fn(u32) -> bool + Send + Sync + 'static,
) {
    ask_again(peer, &[WebRTCKind::Video], move |queue, source| {
        if !sends_pictures(source) {
            return false;
        }
        // The server ignores requests for what it sent less than two round
        // trips ago, so the next one has to follow soon. Without the second
        // setting that takes the time between two pictures.
        set(queue, "rtx-retry-timeout", 20);
        set(queue, "rtx-min-retry-timeout", 20);
        let losses = Mutex::new(Losses::default());
        on_request(queue, "sink", move |(_, packet), again| {
            losses.lock().expect("lost packets").few(packet, again)
        });
        true
    });
}

/// `asks` tells for the queue of each source whether it asks for lost packets.
/// The sender has to offer that, too.
fn ask_again(
    peer: &gst::Element,
    kinds: &'static [WebRTCKind],
    asks: impl Fn(&gst::Element, u32) -> bool + Send + Sync + 'static,
) {
    request_at_once(peer);
    peer.connect("on-new-transceiver", false, |args| {
        let transceiver = args[1].get::<WebRTCRTPTransceiver>().ok()?;
        if kinds.contains(&transceiver.property("kind")) {
            set(&transceiver, "do-nack", true);
        }
        None
    });
    let rtp = peer.downcast_ref::<gst::Bin>();
    if let Some(rtp) = rtp.and_then(|peer| peer.by_name("rtpbin")) {
        // Each source gets a queue that sorts its packets and waits for lost
        // ones. WebRTC lets it ask as well, but looks at any other source of
        // the connection for that.
        rtp.connect("new-jitterbuffer", false, move |args| {
            let queue = args[1].get::<gst::Element>().ok()?;
            let asks = asks(&queue, args[3].get::<u32>().ok()?);
            set(&queue, "do-retransmission", asks);
            if asks {
                // It would also ask for the first packet after a pause before
                // that was sent, and drop it as lost when it comes.
                set(&queue, "rtx-next-seqnum", false);
            }
            None
        });
    }
}

/// The source of a packet and its number.
type Packet = (u32, u16);

/// Decides about every request for a lost packet that passes this pad: which
/// one it is, and whether it was asked for before.
fn on_request(
    element: &gst::Element,
    pad: &str,
    passes: impl Fn(Packet, bool) -> bool + Send + Sync + 'static,
) {
    let Some(pad) = element.static_pad(pad) else {
        return;
    };
    pad.add_probe(gst::PadProbeType::EVENT_UPSTREAM, move |_, info| {
        let request = info
            .event()
            .and_then(|event| event.structure())
            .filter(|request| request.name() == "GstRTPRetransmissionRequest");
        let lost = request.and_then(|request| {
            let source = request.get::<u32>("ssrc").unwrap_or_default();
            let again = request.get::<u32>("retry").is_ok_and(|retry| retry > 0);
            Some(((source, request.get::<u32>("seqnum").ok()? as u16), again))
        });
        match lost {
            Some((packet, again)) if !passes(packet, again) => gst::PadProbeReturn::Handled,
            _ => gst::PadProbeReturn::Ok,
        }
    });
}

/// Whether a stream loses few enough packets to ask for them: not more than one
/// in eight, except for 40 in a row. More means that the link is too narrow.
struct Losses {
    /// Every packet of the stream adds one, and a lost one takes eight.
    left: i32,
    newest: Option<u16>,
}

impl Default for Losses {
    fn default() -> Self {
        Self {
            left: Self::MOST,
            newest: None,
        }
    }
}

impl Losses {
    const MOST: i32 = 8 * 40;

    /// Whether this one may be asked for. `again`: it was counted before.
    fn few(&mut self, packet: u16, again: bool) -> bool {
        if !again {
            // The numbers start over. One shortly before the newest is late.
            let since = packet.wrapping_sub(self.newest.unwrap_or(packet));
            if since < 60_000 {
                self.newest = Some(packet);
                self.left = Self::MOST.min(self.left + i32::from(since));
            }
            // It recovers soon after a time with far too many.
            self.left = (self.left - 8).max(-64);
        }
        self.left >= 0
    }
}

/// What a peer sends again. The picture has to make room for it.
pub(crate) struct Again {
    sender: glib::WeakRef<gst::Element>,
    spent: Mutex<Spent>,
}

impl Again {
    pub(crate) fn new() -> Arc<Self> {
        Arc::new(Self {
            sender: Default::default(),
            spent: Mutex::new(Spent::new(Instant::now())),
        })
    }

    /// Takes every request that reaches a sending peer, from before its first
    /// offer on.
    pub(crate) fn watch(self: &Arc<Self>, peer: &gst::Element) {
        let again = self.clone();
        on_new(peer, "rtprtxsend", move |sender| {
            again.sender.set(Some(sender));
            let again = again.clone();
            on_request(sender, "src", move |packet, _| again.spent().takes(packet));
        });
    }

    /// How much of the rate of a picture it takes, in kbit/s.
    pub(crate) fn part_of(&self, kbps: u32) -> u32 {
        self.spent().part_of(kbps)
    }

    /// How many lost packets were sent again so far.
    pub(crate) fn packets(&self) -> i64 {
        self.spent().packets
    }

    fn spent(&self) -> MutexGuard<'_, Spent> {
        let mut spent = self.spent.lock().expect("packets sent again");
        if let Some(sender) = self.sender.upgrade() {
            // Not all are answered: browsers also ask for sound, which isn't
            // sent again to them.
            spent.settle(sender.property("num-rtx-requests"), Instant::now());
        }
        spent
    }
}

/// How much of the rate went to packets that were sent again, in the last
/// seconds. A quarter is the most: a link that loses more needs less, and not
/// the same once more.
struct Spent {
    share: f64,
    at: Instant,
    kbps: f64,
    /// How many requests were answered, and what the last one was for.
    answered: u32,
    last: Packet,
    packets: i64,
    /// Some are asked for more than once.
    newest: VecDeque<Packet>,
}

impl Spent {
    const MOST: f64 = 0.25;
    /// How long a packet counts, in seconds.
    const MEMORY: f64 = 3.0;
    /// About the size of a packet with a part of a picture, in kbit.
    const PACKET: f64 = 10.0;

    fn new(at: Instant) -> Self {
        Self {
            share: 0.0,
            at,
            kbps: 1.0,
            answered: 0,
            last: (0, 0),
            packets: 0,
            newest: VecDeque::new(),
        }
    }

    /// The share that one packet takes.
    fn one(&self) -> f64 {
        Self::PACKET / (Self::MEMORY * self.kbps)
    }

    /// `answered`: how many requests were answered by now.
    fn settle(&mut self, answered: u32, now: Instant) {
        let passed = now.saturating_duration_since(self.at).as_secs_f64();
        self.at = now;
        self.share *= (-passed / Self::MEMORY).exp();
        if std::mem::replace(&mut self.answered, answered) != answered {
            self.share += self.one();
            if !self.newest.contains(&self.last) {
                self.packets += 1;
                self.newest.push_front(self.last);
                self.newest.truncate(256);
            }
        }
    }

    /// This packet is asked for. Returns whether it may be sent again.
    fn takes(&mut self, packet: Packet) -> bool {
        self.last = packet;
        self.share + self.one() <= Self::MOST
    }

    fn part_of(&mut self, kbps: u32) -> u32 {
        self.kbps = f64::from(kbps.max(1));
        (self.kbps * self.share.min(Self::MOST)) as u32
    }
}

/// The offer of a presenter as its viewer gets it. A browser refuses a line for
/// sound with a second source, so the one that sends it again stays unnamed. A
/// native viewer knows its packets by their format.
pub(crate) fn wire_offer(offer: &SDPMessageRef) -> Result<String, glib::BoolError> {
    let mut offer = offer.to_owned();
    for sound in offer.medias_mut().filter(|m| m.media() == Some("audio")) {
        let group = sound.attribute_val("ssrc-group").unwrap_or_default();
        let Some(again) = group.split(' ').nth(2).map(str::to_owned) else {
            continue;
        };
        for i in (0..sound.attributes_len()).rev() {
            let names_it = sound.attribute(i).is_some_and(|attribute| {
                let source = attribute.value().unwrap_or_default().split(' ').next();
                attribute.key() == "ssrc-group"
                    || attribute.key() == "ssrc" && source == Some(&again)
            });
            if names_it {
                sound.remove_attribute(i)?;
            }
        }
    }
    offer.as_text()
}

/// Lets a peer send its requests at once, for a whole picture and for lost
/// packets. A new session expects 64 kbit/s until its first regular report
/// after seconds, and holds a request back for up to 0.6 seconds to spend
/// only 5 % of that on them.
fn request_at_once(peer: &gst::Element) {
    on_new(peer, "rtpsession", |session| {
        session.set_property("bandwidth", 20_000_000f64);
    });
}

/// Calls this for every element of a kind that a peer builds from now on.
fn on_new(
    peer: &gst::Element,
    kind: &'static str,
    found: impl Fn(&gst::Element) + Send + Sync + 'static,
) {
    peer.downcast_ref::<gst::Bin>()
        .expect("webrtcbin")
        .connect_deep_element_added(move |_, _, child| {
            if child.factory().is_some_and(|f| f.name() == kind) {
                found(child);
            }
        });
}

/// An older GStreamer may lack a property. Then it does without.
fn set(object: &impl IsA<glib::Object>, property: &str, value: impl Into<glib::Value>) {
    if object.has_property(property) {
        object.set_property(property, value);
    }
}

/// Which pictures of a stream go to its decoder. One made from a picture that
/// is missing would smear.
///
/// - Waiting: none, until one comes that needs no earlier one. The next
///   request for that may go out at this time.
/// - Open: all of them, until one is missing. The time stays, so that requests
///   keep their distance on a bad connection, too.
/// - Resting: none, because nobody looks.
///
/// Packets, pictures and a look away move it. No state is terminal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Gate {
    Waiting(Instant),
    Open(Instant),
    Resting,
}

impl Gate {
    /// A packet came that somebody wants to see, or somebody looks again.
    /// `gap`: one before it is lost for good. Returns whether to ask for a
    /// whole picture.
    fn packet(&mut self, gap: bool, now: Instant) -> bool {
        let due = match *self {
            Self::Open(_) if !gap => return false,
            Self::Open(due) | Self::Waiting(due) => due,
            Self::Resting => now,
        };
        let asks = now >= due;
        *self = Self::Waiting(if asks { now + PATIENCE } else { due });
        asks
    }

    /// A picture is in front of the decoder. `whole`: it needs no earlier one.
    /// `gap`: one before it is missing. Returns whether it may pass.
    fn picture(&mut self, whole: bool, gap: bool) -> bool {
        match *self {
            Self::Waiting(due) if whole => *self = Self::Open(due),
            Self::Open(due) if gap && !whole => *self = Self::Waiting(due),
            _ => {}
        }
        matches!(self, Self::Open(_))
    }

    /// Nobody looks. Returns whether that is new.
    fn rest(&mut self) -> bool {
        std::mem::replace(self, Self::Resting) != Self::Resting
    }
}

/// How long a whole picture may take before it is asked for again. The request
/// can get lost, and so can the picture.
pub(crate) const PATIENCE: Duration = Duration::from_millis(500);

/// The pictures of a stream on their way to its decoder, with a [`Gate`]. All
/// requests for a whole picture come from here.
pub(crate) struct Pictures(Mutex<Gate>);

impl Pictures {
    /// Asks for the first picture if it hasn't come after this time.
    pub(crate) fn new(patience: Duration) -> Arc<Self> {
        Arc::new(Self(Mutex::new(Gate::Waiting(Instant::now() + patience))))
    }

    fn gate(&self) -> MutexGuard<'_, Gate> {
        self.0.lock().expect("picture gate")
    }

    /// Takes every packet on its way to the depayloader, which has this input.
    pub(crate) fn watch(self: &Arc<Self>, input: &gst::Pad, frames: Option<FrameSink>) {
        let pictures = self.clone();
        input.add_probe(BOTH_WAYS, move |pad, info| {
            if let Some(packet) = info.buffer() {
                let frames = frames.as_ref();
                if !frames.is_some_and(|frames| pictures.rests(frames, pad, packet)) {
                    pictures.packet(pad, packet);
                }
            } else if asks(info) {
                // It would ask for every picture before the first whole one.
                return gst::PadProbeReturn::Handled;
            }
            gst::PadProbeReturn::Ok
        });
    }

    /// Asks for a whole picture when one is needed. Every packet that somebody
    /// wants to see has to come here, on the pad where it arrives.
    pub(crate) fn packet(&self, pad: &gst::Pad, packet: &gst::Buffer) {
        let gap = packet.flags().contains(gst::BufferFlags::DISCONT);
        if self.gate().packet(gap, Instant::now()) {
            request(pad, packet);
        }
    }

    /// Whether nobody looks at the frames. As soon as somebody does, it asks
    /// for a whole picture: a still screen sends hardly anything by itself.
    pub(crate) fn rests(
        self: &Arc<Self>,
        frames: &FrameSink,
        pad: &gst::Pad,
        packet: &gst::Buffer,
    ) -> bool {
        if !frames.is_unseen() {
            return false;
        }
        if self.gate().rest() {
            let (pictures, pad, packet) = (Arc::downgrade(self), pad.downgrade(), packet.clone());
            frames.when_seen(move || {
                if let (Some(pictures), Some(pad)) = (pictures.upgrade(), pad.upgrade()) {
                    pictures.packet(&pad, &packet);
                }
            });
        }
        true
    }

    /// Puts the gate in front of the decoder with this input. Everything
    /// before it goes on, and so does the sound. A picture that could harm the
    /// decoder counts as missing.
    pub(crate) fn guard(self: &Arc<Self>, input: &gst::Pad) {
        let pictures = self.clone();
        let frames = Mutex::new(None);
        input.add_probe(BOTH_WAYS, move |pad, info| {
            let (whole, gap) = if let Some(picture) = info.buffer() {
                let flags = picture.flags();
                let mut frames = frames.lock().expect("frames in front of a decoder");
                if is_harmless(&mut frames, pad, picture) {
                    (
                        !flags.contains(gst::BufferFlags::DELTA_UNIT),
                        flags.contains(gst::BufferFlags::DISCONT),
                    )
                } else {
                    // As good as missing.
                    (false, true)
                }
            } else if asks(info) {
                // It couldn't use one, which is as good as missing.
                (false, true)
            } else {
                return gst::PadProbeReturn::Ok;
            };
            if pictures.gate().picture(whole, gap) {
                gst::PadProbeReturn::Ok
            } else {
                gst::PadProbeReturn::Handled
            }
        });
    }
}

/// Data on its way to the decoder, and requests on their way back.
const BOTH_WAYS: gst::PadProbeType =
    gst::PadProbeType::BUFFER.union(gst::PadProbeType::EVENT_UPSTREAM);

/// Whether the decoder behind this pad may see the picture. Some values would
/// end the whole program or take gigabytes of memory, and whoever shares a
/// screen decides about them. `frames` knows what the pictures before it said.
fn is_harmless(frames: &mut Option<Frames>, pad: &gst::Pad, picture: &gst::BufferRef) -> bool {
    if frames.is_none() {
        let caps = pad.current_caps();
        let codec = caps
            .as_ref()
            .and_then(|caps| match caps.structure(0)?.name().as_str() {
                "video/x-vp8" => Some(PictureCodec::Vp8),
                "video/x-vp9" => Some(PictureCodec::Vp9),
                "video/x-av1" => Some(PictureCodec::Av1),
                _ => None,
            });
        *frames = codec.map(Frames::live);
    }
    let Some(frames) = frames else {
        return false;
    };
    let bytes = picture.map_readable();
    bytes.is_ok_and(|bytes| frames.is_harmless(&bytes))
}

/// Whether a depayloader or a decoder asks for a whole picture. They name no
/// source, unlike [`request`].
fn asks(info: &gst::PadProbeInfo) -> bool {
    info.event()
        .and_then(|event| event.structure())
        .is_some_and(|s| s.name() == "GstForceKeyUnit" && !s.has_field("ssrc"))
}

/// Asks the sender of this packet for a whole picture. `all-headers` would
/// make it a FIR, which the media server of calls ignores.
fn request(pad: &gst::Pad, packet: &gst::Buffer) {
    let Ok(map) = packet.map_readable() else {
        return;
    };
    let [first, format, _, _, _, _, _, _, a, b, c, d, ..] = *map.as_slice() else {
        return;
    };
    if first >> 6 != 2 {
        return;
    }
    let request = gst::Structure::builder("GstForceKeyUnit")
        .field("ssrc", u32::from_be_bytes([a, b, c, d]))
        .field("payload", u32::from(format & 0x7f))
        .field("running-time", gst::ClockTime::NONE)
        .field("all-headers", false)
        .field("count", 0u32)
        .build();
    let _ = pad.push_event(gst::event::CustomUpstream::new(request));
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;
    use crate::clip::{fixtures, webm};

    const WHOLE: (bool, bool) = (true, false);
    const NEXT: (bool, bool) = (false, false);
    const AFTER_A_GAP: (bool, bool) = (false, true);

    #[test]
    fn nothing_made_from_a_missing_picture_is_shown() {
        let mut gate = Gate::Waiting(Instant::now());
        let mut passes = |(whole, gap)| gate.picture(whole, gap);
        assert!(!passes(NEXT), "the first one has to be whole");
        assert!(passes(WHOLE) && passes(NEXT) && passes(NEXT));
        assert!(!passes(AFTER_A_GAP) && !passes(NEXT) && !passes(NEXT));
        assert!(passes((true, true)), "it needs none that is missing");
        assert!(passes(NEXT) && passes(WHOLE) && passes(NEXT));
    }

    #[test]
    fn a_whole_picture_is_asked_for_at_once_and_again_until_one_comes() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let mut gate = Gate::Waiting(start);
        assert!(gate.packet(true, start));
        for lost in 1..=20 {
            assert!(!gate.packet(false, at(500 * lost - 1)));
            assert!(gate.packet(false, at(500 * lost)), "request {lost}");
        }
        assert!(gate.picture(true, false));
        assert!(!gate.packet(false, at(20_000)), "it has what it needs");

        // A packet is lost for good before its picture is complete.
        assert!(gate.packet(true, at(21_000)));
        assert!(!gate.picture(false, false));
        assert!(gate.picture(true, false));
        // The next one is lost right after that. Requests keep their distance.
        assert!(!gate.packet(true, at(21_200)));
        assert!(!gate.picture(false, false));
        assert!(!gate.packet(false, at(21_499)));
        assert!(gate.packet(false, at(21_500)));
        // A picture that was on its way opens the gate, and the gap follows.
        assert!(gate.picture(true, false));
        assert!(!gate.picture(false, true));
        assert!(!gate.packet(false, at(21_999)));
        assert!(gate.packet(false, at(22_000)));
    }

    #[test]
    fn a_stream_rests_while_nobody_looks_and_asks_at_once_when_somebody_does() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let mut gate = Gate::Open(at(500));
        assert!(gate.rest());
        assert!(!gate.rest(), "it rests already");
        assert!(!gate.picture(false, false) && !gate.picture(true, false));
        assert!(gate.packet(false, at(10)), "however short that was");
        assert!(!gate.packet(false, at(509)));
        assert!(gate.rest(), "away again before one came");
        assert!(gate.packet(false, at(520)));
        assert!(gate.picture(true, false) && gate.picture(false, false));
    }

    #[test]
    fn the_offer_of_a_presenter_names_one_source_for_its_sound() {
        crate::ensure_gstreamer().unwrap();
        let line = |kind, sources| {
            format!(
                "m={kind} 9 UDP/TLS/RTP/SAVPF 111 98\r\na=rtpmap:98 rtx/48000\r\n\
                 a=fmtp:98 apt=111\r\n{sources}"
            )
        };
        let both = "a=ssrc-group:FID 1 12\r\na=ssrc:1 cname:me\r\na=ssrc:12 msid:a b\r\n\
                    a=ssrc:12 cname:me\r\na=ssrc:123 cname:other\r\n";
        let one = "a=ssrc:1 cname:me\r\na=ssrc:123 cname:other\r\n";
        let head = "v=0\r\no=- 1 1 IN IP4 127.0.0.1\r\ns=-\r\nt=0 0\r\n";
        let offer = [head, &line("video", both), &line("audio", both)].concat();
        let offer = gstreamer_sdp::SDPMessage::parse_buffer(offer.as_bytes()).unwrap();
        assert_eq!(
            wire_offer(&offer).unwrap(),
            [head, &line("video", both), &line("audio", one)].concat()
        );
    }

    #[test]
    fn lost_packets_are_asked_for_until_too_many_are_lost() {
        let mut losses = Losses::default();
        // Every tenth one, and the numbers start over.
        for packet in (0..200_000u32).step_by(10) {
            assert!(losses.few(packet as u16, false), "{packet}");
        }
        assert!(losses.few(0, true), "again, as nothing came");
        let mut asked = 0;
        for packet in (0..8_000).step_by(4) {
            asked += u32::from(losses.few(packet, false));
        }
        assert!(
            asked < 100,
            "every fourth one is lost, and it asks for {asked}"
        );
        assert!(!losses.few(7_996, true), "not again either");
        // The link carries what it gets once more.
        assert!(!losses.few(8_010, false));
        assert!(losses.few(8_110, false));
    }

    #[test]
    fn packets_lost_in_a_row_are_asked_for() {
        let mut losses = Losses::default();
        for start in [0u16, 40_000, 14_464, 54_464] {
            // The requests of a gap come in any order.
            for packet in (0..40).rev() {
                assert!(losses.few(start.wrapping_add(packet), false));
            }
            assert!(losses.few(start, true));
        }
        for packet in 60_000..60_060 {
            losses.few(packet, false);
        }
        assert!(
            !losses.few(60_060, false),
            "an outage needs a whole picture"
        );
    }

    #[test]
    fn a_quarter_of_the_rate_is_sent_again_at_most() {
        let start = Instant::now();
        let mut spent = Spent::new(start);
        assert!(!spent.takes((1, 0)), "nothing is sent yet");
        assert_eq!(spent.part_of(4000), 0);
        // 500 requests per second, always two for the same packet.
        let mut sent = 0;
        for request in 0..5_000u16 {
            spent.settle(sent, start + Duration::from_millis(2 * u64::from(request)));
            sent += u32::from(spent.takes((1, request / 2)));
        }
        // 1000 kbit/s for 10 seconds, and for 3 in advance.
        assert!((1_250..=1_310).contains(&sent), "{sent} packets");
        let later = |seconds| start + Duration::from_secs(seconds);
        spent.settle(sent, later(10));
        assert!((950..=1_000).contains(&spent.part_of(4000)));
        // The rate falls, but not the share that is left for the next ones.
        spent.settle(sent, later(12));
        assert!((120..=140).contains(&spent.part_of(1000)));
        assert!(spent.takes((1, 9_000)));
        spent.settle(sent, later(60));
        assert_eq!(spent.part_of(4000), 0);
        // A request without an answer takes nothing.
        assert!((0..5_000).all(|packet| spent.takes((1, packet))));
        assert_eq!(spent.part_of(4000), 0);
    }

    #[test]
    fn a_packet_counts_once_however_often_it_is_sent_again() {
        let now = Instant::now();
        let mut spent = Spent::new(now);
        spent.part_of(4000);
        let mut answered = 0;
        for packet in [(1, 7), (1, 8), (1, 7), (2, 7), (1, 8)] {
            assert!(spent.takes(packet));
            answered += 1;
            spent.settle(answered, now);
        }
        assert_eq!(spent.packets, 3);
        spent.settle(answered, now);
        assert_eq!(spent.packets, 3, "nothing happened since");
    }

    /// Two linked pads, and what is asked for at the second one.
    fn way() -> (
        gst::Pad,
        gst::Pad,
        std::sync::mpsc::Receiver<gst::Structure>,
    ) {
        crate::ensure_gstreamer().unwrap();
        let from = gst::Pad::builder(gst::PadDirection::Src).build();
        let to = gst::Pad::builder(gst::PadDirection::Sink)
            .chain_function(|_, _, _| Ok(gst::FlowSuccess::Ok))
            .build();
        from.set_active(true).unwrap();
        to.set_active(true).unwrap();
        from.link(&to).unwrap();
        from.push_event(gst::event::StreamStart::new("pictures"));
        let time = gst::FormattedSegment::<gst::ClockTime>::new();
        from.push_event(gst::event::Segment::new(&time));
        let (ask, asked) = std::sync::mpsc::channel();
        from.add_probe(gst::PadProbeType::EVENT_UPSTREAM, move |_, info| {
            let event = info.event().and_then(|event| event.structure());
            let _ = ask.send(event.unwrap().to_owned());
            gst::PadProbeReturn::Handled
        });
        (from, to, asked)
    }

    fn packet(source: u8, format: u8) -> gst::Buffer {
        gst::Buffer::from_slice([128, format, 0, 0, 0, 0, 0, 0, 1, 2, 3, source])
    }

    #[test]
    fn a_request_names_the_source_of_the_packet_and_is_a_pli() {
        let (_from, to, asked) = way();
        let pictures = Pictures::new(Duration::ZERO);
        pictures.packet(&to, &packet(4, 224));
        pictures.packet(&to, &packet(4, 224));
        let request = asked.try_recv().unwrap();
        assert_eq!(request.name(), "GstForceKeyUnit");
        assert_eq!(request.get::<u32>("ssrc"), Ok(0x01020304));
        assert_eq!(request.get::<u32>("payload"), Ok(96));
        assert_eq!(request.get::<bool>("all-headers"), Ok(false));
        assert!(asked.try_recv().is_err());
    }

    #[test]
    fn what_a_depayloader_or_a_decoder_asks_for_goes_through_the_gate() {
        let (from, to, asked) = way();
        let pictures = Pictures::new(Duration::ZERO);
        pictures.watch(&to, None);
        let (_, decoder, _) = way();
        pictures.guard(&decoder);
        let ask = |pad: &gst::Pad| {
            let request = gst::Structure::new_empty("GstForceKeyUnit");
            let _ = pad.push_event(gst::event::CustomUpstream::new(request));
        };
        ask(&to);
        assert!(asked.try_recv().is_err(), "a storm");
        from.push(packet(4, 96)).unwrap();
        asked.try_recv().unwrap();
        assert!(pictures.gate().picture(true, false));
        *pictures.gate() = Gate::Open(Instant::now());
        from.push(packet(4, 96)).unwrap();
        assert!(asked.try_recv().is_err(), "nothing is missing");
        ask(&decoder);
        assert!(asked.try_recv().is_err());
        from.push(packet(4, 96)).unwrap();
        asked.try_recv().unwrap();
    }

    /// How many pictures a decoder makes of these packets, behind the gate.
    fn decoded(name: &str, damage: impl Fn(&mut Vec<Vec<u8>>)) -> Option<(usize, usize)> {
        crate::ensure_gstreamer().unwrap();
        let file = fixtures::file(name);
        let track = webm::read(file).unwrap().picture.unwrap();
        let (caps, parts) = match track.codec {
            PictureCodec::Vp8 => ("video/x-vp8", "vp8dec"),
            PictureCodec::Vp9 => ("video/x-vp9", "vp9parse ! vp9dec"),
            // It finds out by itself that a stream is live, and then holds no picture back.
            PictureCodec::Av1 => ("video/x-av1", "av1parse ! dav1ddec max-frame-delay=1"),
        };
        let way =
            format!("appsrc name=in format=time caps={caps} ! {parts} name=decoder ! fakesink");
        let Ok(way) = gst::parse::launch(&way) else {
            eprintln!("skipped {name}: a plugin is missing");
            return None;
        };
        let way = way.downcast::<gst::Pipeline>().unwrap();
        let decoder = way.by_name("decoder").unwrap();
        Pictures::new(Duration::ZERO).guard(&decoder.static_pad("sink").unwrap());
        let shown = Arc::new(AtomicUsize::new(0));
        let count = shown.clone();
        let output = decoder.static_pad("src").unwrap();
        output.add_probe(gst::PadProbeType::BUFFER, move |_, _| {
            count.fetch_add(1, Ordering::Relaxed);
            gst::PadProbeReturn::Ok
        });
        way.set_state(gst::State::Playing).unwrap();
        let input = way.by_name("in").unwrap();
        let mut packets: Vec<_> = track
            .index
            .iter()
            .map(|e| file[e.place()].to_vec())
            .collect();
        let whole = packets.len();
        damage(&mut packets);
        for (at, packet) in packets.into_iter().enumerate() {
            let mut packet = gst::Buffer::from_slice(packet);
            let about = packet.get_mut().unwrap();
            about.set_pts(gst::ClockTime::from_mseconds(33 * at as u64));
            // As a depayloader says it. A parser finds out by itself.
            if !track.index[at % whole].key {
                about.set_flags(gst::BufferFlags::DELTA_UNIT);
            }
            let _: gst::FlowReturn = input.emit_by_name("push-buffer", &[&packet]);
        }
        let _: gst::FlowReturn = input.emit_by_name("end-of-stream", &[]);
        let ends = [gst::MessageType::Eos, gst::MessageType::Error];
        let bus = way.bus().unwrap();
        let end = bus.timed_pop_filtered(gst::ClockTime::from_seconds(20), &ends);
        way.set_state(gst::State::Null).unwrap();
        assert_eq!(end.unwrap().type_(), gst::MessageType::Eos, "{name}");
        Some((shown.load(Ordering::Relaxed), whole))
    }

    #[test]
    fn a_decoder_gets_every_picture_of_a_good_stream() {
        for name in [
            "chromium-vp8",
            "chromium-vp9",
            "chromium-resized-vp9",
            "chromium-av1.webm",
            "chromium-resized-av1",
            "svt-resized-av1",
        ] {
            if let Some((shown, whole)) = decoded(name, |_| ()) {
                assert_eq!(shown, whole, "{name}");
            }
        }
    }

    /// Each of these bits makes a color that does not exist out of one that does. `dav1ddec`
    /// ends the whole program when it sees one, so this test can only pass or end all of them.
    #[test]
    fn what_would_end_the_program_never_gets_to_a_decoder() {
        for bit in [104, 107, 108, 123] {
            let shown = decoded("chromium-av1.webm", |packets| {
                let good = packets.clone();
                packets[0][bit / 8] ^= 0x80 >> (bit % 8);
                packets.extend(good);
            });
            if let Some((shown, whole)) = shown {
                assert_eq!(shown, whole, "bit {bit}: only what came after it");
            }
        }
    }
}
