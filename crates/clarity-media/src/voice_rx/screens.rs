use super::*;
use crate::{FrameSink, VideoFrame};

type Selection = (String, String, FrameSink);
type Publication = (String, String);

struct Route {
    // The allocation identifies one uninterrupted delivery period. A
    // resumed publication can reuse both IDs and the desktop frame slot.
    key: Arc<Publication>,
    sink: FrameSink,
    stats: metrics::Interval,
}

/// Video bindings are the intersection of explicit selections and SDP.
/// A new offer replaces all media-line identities. Stop, source changes
/// and leaving revoke delivery immediately, including queued decoder output.
#[derive(Clone, Default)]
pub(super) struct Screens(Arc<Mutex<Routes>>);

#[derive(Default)]
struct Routes {
    sources: std::collections::HashSet<(u32, u32)>,
    selected: Vec<Route>,
    video: HashMap<u32, Option<(String, String)>>,
}

fn identity(msid: &str) -> Option<(String, String)> {
    let mut fields = msid.split_ascii_whitespace();
    let (peer, stream) = fields.next()?.split_once('|')?;
    let track = if stream.starts_with("TR_") {
        stream
    } else {
        fields.next()?
    };
    if peer.is_empty() || track.is_empty() || peer.len() > 128 || track.len() > 128 {
        return None;
    }
    Some((peer.to_owned(), track.to_owned()))
}

pub(super) fn publication(media: &gstreamer_sdp::SDPMediaRef) -> Option<(String, String)> {
    media.attribute_val("msid").and_then(identity).or_else(|| {
        media
            .attributes()
            .filter(|a| a.key() == "ssrc")
            .find_map(|a| identity(a.value()?.split_once(" msid:")?.1))
    })
}

/// The RTP sources the offer lists for each media line of one kind.
pub(super) fn sources(message: &SDPMessage, kind: &str) -> std::collections::HashSet<(u32, u32)> {
    message
        .medias()
        .enumerate()
        .filter(|(_, media)| media.media() == Some(kind))
        .flat_map(|(line, media)| {
            media
                .attributes()
                .filter(|a| a.key() == "ssrc")
                .filter_map(move |a| {
                    let (ssrc, _) = a.value()?.split_once(' ')?;
                    Some((line as u32, ssrc.parse().ok()?))
                })
        })
        .collect()
}

impl Screens {
    pub(super) fn select(&self, mut selected: Vec<Selection>) {
        selected.truncate(2);
        let mut routes = self.0.lock().expect("screen routes");
        let mut old = std::mem::take(&mut routes.selected);
        routes.selected = selected
            .into_iter()
            .map(|(peer, track, sink)| {
                let key = (peer, track);
                old.iter()
                    .position(|r| *r.key == key && Arc::ptr_eq(&r.sink, &sink))
                    .map(|index| old.swap_remove(index))
                    .unwrap_or_else(|| Route {
                        key: Arc::new(key),
                        sink,
                        stats: Default::default(),
                    })
            })
            .collect();
    }

    pub(super) fn stats(&self) -> Vec<(String, ScreenStats)> {
        self.0
            .lock()
            .expect("screen routes")
            .selected
            .iter_mut()
            .map(|r| (r.key.1.clone(), r.stats.sample()))
            .collect()
    }

    pub(super) fn offer(&self, message: &SDPMessage) {
        let sources = sources(message, "video");
        let video = message
            .medias()
            .enumerate()
            .filter_map(|(line, media)| {
                if media.media() != Some("video") {
                    return None;
                }
                Some((line as u32, publication(media)))
            })
            .collect();
        let mut routes = self.0.lock().expect("screen routes");
        routes.video = video;
        routes.sources = sources;
    }

    fn deliver(&self, line: u32, key: &Arc<Publication>, frame: VideoFrame) {
        let mut routes = self.0.lock().expect("screen routes");
        if routes.video.get(&line).and_then(Option::as_ref) != Some(key.as_ref()) {
            return;
        }
        if let Some(route) = routes
            .selected
            .iter_mut()
            .find(|r| Arc::ptr_eq(&r.key, key))
        {
            route.stats.frame(frame.width, frame.height);
            if let Ok(mut slot) = route.sink.try_lock() {
                *slot = Some(frame);
            }
        }
    }

    pub(super) fn attach(&self, pipe: &gst::Pipeline, pad: &gst::Pad) -> Option<Result<(), ()>> {
        let line = pad
            .property::<WebRTCRTPTransceiver>("transceiver")
            .property::<u32>("mlineindex");
        let key = self
            .0
            .lock()
            .expect("screen routes")
            .video
            .get(&line)?
            .clone();
        // Queue before decoder construction so slow plugin startup cannot
        // hold up the WebRTC streaming thread. Identity flattens RTP lists.
        let branch = match gst::parse::bin_from_description(
            "queue leaky=downstream max-size-time=200000000 max-size-buffers=256 ! identity ! fakesink name=drain async=false sync=false",
            true,
        ) {
            Ok(branch) => branch,
            Err(_) => return Some(Err(())),
        };
        let Some(input) = branch.by_name("drain").and_then(|e| e.static_pad("sink")) else {
            return Some(Err(()));
        };
        {
            let initial = key.clone();
            let monitor = self.clone();
            metrics::probe(&input, move |packet| {
                let mut routes = monitor.0.lock().expect("screen routes");
                let Some(track) = routes.video.get(&line).cloned().flatten() else {
                    return;
                };
                if (initial.as_ref() == Some(&track)
                    || routes.sources.contains(&(line, packet.ssrc)))
                    && let Some(route) = routes.selected.iter_mut().find(|r| *r.key == track)
                {
                    route.stats.packet(packet);
                }
            });
        }
        let routes = self.clone();
        let current = Mutex::new(None);
        input.add_probe(gst::PadProbeType::BUFFER, move |pad, info| {
            if let Some(buffer) = info.buffer()
                && let Some(caps) = pad.current_caps()
                && let Some(encoding) = codec(&caps)
                && let Some(id) = routes.packet_key(line, key.as_ref(), buffer)
            {
                let next = (encoding, id);
                let mut decoder = current.lock().expect("screen decoder");
                if decoder.as_ref().is_none_or(|((codec, key), _)| {
                    *codec != encoding || !Arc::ptr_eq(key, &next.1)
                }) {
                    let sink = routes.clone();
                    let track = next.1.clone();
                    let branch = Decoder::new(encoding, pad, move |frame| {
                        sink.deliver(line, &track, frame)
                    });
                    *decoder = Some((next, branch));
                }
                if let Some((_, Ok(branch))) = decoder.as_ref() {
                    branch.push(pad, &caps, buffer);
                }
            }
            gst::PadProbeReturn::Ok
        });
        Some(attach_video(pipe, pad, branch))
    }

    fn packet_key(
        &self,
        line: u32,
        initial: Option<&(String, String)>,
        buffer: &gst::BufferRef,
    ) -> Option<Arc<Publication>> {
        let routes = self.0.lock().expect("screen routes");
        let key = routes.video.get(&line)?.as_ref()?;
        // Only an explicit SSRC binding can move a retained pad to a
        // replacement publication. Delayed decoder callbacks keep the old ID.
        if Some(key) != initial {
            let map = buffer.map_readable().ok()?;
            let ssrc = u32::from_be_bytes(map.as_slice().get(8..12)?.try_into().ok()?);
            if !routes.sources.contains(&(line, ssrc)) {
                return None;
            }
        }
        routes
            .selected
            .iter()
            .find(|r| r.key.as_ref() == key)
            .map(|r| r.key.clone())
    }
}

pub(super) fn append_codecs(caps: &mut gst::CapsRef) {
    let deny = std::env::var("CLARITY_DECODE_DENY").unwrap_or_default();
    let available = |name: &str| gst::ElementFactory::find(name).is_some();
    for (name, supported) in [
        ("VP8", available("rtpvp8depay") && available("vp8dec")),
        (
            "AV1",
            available("rtpav1depay")
                && available("av1parse")
                && available("decodebin")
                && [
                    "dav1ddec",
                    "av1dec",
                    "vaav1dec",
                    "nvav1dec",
                    "d3d11av1dec",
                    "d3d12av1dec",
                ]
                .into_iter()
                .any(available),
        ),
    ] {
        if supported
            && !deny
                .split(',')
                .any(|item| item.trim().eq_ignore_ascii_case(name))
        {
            caps.append(
                gst::Caps::builder("application/x-rtp")
                    .field("media", "video")
                    .field("encoding-name", name)
                    .field("clock-rate", 90000i32)
                    .field("rtcp-fb-nack-pli", true)
                    .build(),
            );
        }
    }
}

fn codec(caps: &gst::CapsRef) -> Option<&'static str> {
    match caps.structure(0)?.get::<&str>("encoding-name").ok()? {
        "VP8" => Some("VP8"),
        "AV1" => Some("AV1"),
        _ => None,
    }
}

/// Preparing enters Waiting on the first packet after plugin setup. Incoming
/// packets trigger at most three retries, spaced 1, 2 and 4 seconds apart.
/// A decoded frame or the last retry enters terminal Done. No timer can
/// outlive a paused screen or request a frame for a later decoder.
enum Startup {
    Preparing,
    Waiting { next: Instant, delay: Duration },
    Done,
}

impl Startup {
    fn new(now: Instant) -> Self {
        let delay = Duration::from_secs(1);
        Self::Waiting {
            next: now + delay,
            delay,
        }
    }

    fn packet(&mut self, now: Instant) -> bool {
        if matches!(self, Self::Preparing) {
            *self = Self::new(now);
            return true;
        }
        let Self::Waiting { next, delay } = self else {
            return false;
        };
        if now < *next {
            return false;
        }
        if *delay == Duration::from_secs(4) {
            *self = Self::Done;
        } else {
            *delay *= 2;
            *next = now + *delay;
        }
        true
    }

    fn decoded(&mut self) {
        *self = Self::Done;
    }
}

// Video has a separate bus so decoder or format failures never stop voice.
struct Decoder {
    pipe: gst::Pipeline,
    feed: gst::Element,
    startup: Arc<Mutex<Startup>>,
}

impl Drop for Decoder {
    fn drop(&mut self) {
        let pipe = self.pipe.clone();
        spawn_teardown("group-video", move || {
            let _ = pipe.set_state(gst::State::Null);
        });
    }
}

impl Decoder {
    fn new(
        encoding: &str,
        upstream: &gst::Pad,
        deliver: impl Fn(VideoFrame) + Send + Sync + 'static,
    ) -> Result<Self, ()> {
        let pipe = gst::Pipeline::new();
        let feed = gst::parse::launch(
            "appsrc is-live=true format=time max-buffers=256 leaky-type=downstream",
        )
        .map_err(|_| ())?;
        let startup = Arc::new(Mutex::new(Startup::Preparing));
        let receiving = startup.clone();
        let decoder = video_decoder(encoding, move |frame| {
            receiving.lock().expect("decoder startup").decoded();
            deliver(frame);
        })?;
        let weak = upstream.downgrade();
        feed.static_pad("src").ok_or(())?.add_probe(
            gst::PadProbeType::EVENT_UPSTREAM,
            move |_, info| {
                if let Some(event) = info.event()
                    && event
                        .structure()
                        .is_some_and(|s| s.name() == "GstForceKeyUnit")
                    && let Some(pad) = weak.upgrade()
                {
                    let _ = pad.push_event(event.clone());
                }
                gst::PadProbeReturn::Ok
            },
        );
        pipe.add_many([&feed, decoder.upcast_ref()])
            .map_err(|_| ())?;
        feed.link(&decoder).map_err(|_| ())?;
        let branch = Self {
            pipe,
            feed,
            startup,
        };
        branch
            .pipe
            .bus()
            .ok_or(())?
            .set_sync_handler(|_, _| gst::BusSyncReply::Drop);
        branch.pipe.set_state(gst::State::Playing).map_err(|_| ())?;
        Ok(branch)
    }

    fn request_frame(upstream: &gst::Pad, packet: &gst::BufferRef) {
        // A resumed decoder can join mid-GOP without a sequence gap.
        // Name the current RTP source and payload for rtpsession's PLI
        // handler, even when the pad has survived a subscription change.
        let Ok(map) = packet.map_readable() else {
            return;
        };
        let [first, pt, _, _, _, _, _, _, a, b, c, d, ..] = *map.as_slice() else {
            return;
        };
        if first >> 6 != 2 {
            return;
        }
        let request = gst::Structure::builder("GstForceKeyUnit")
            .field("ssrc", u32::from_be_bytes([a, b, c, d]))
            .field("payload", u32::from(pt & 0x7f))
            .field("running-time", gst::ClockTime::NONE)
            .field("all-headers", false)
            .field("count", 0u32)
            .build();
        let _ = upstream.push_event(gst::event::CustomUpstream::new(request));
    }

    fn request_if_due(&self, upstream: &gst::Pad, packet: &gst::BufferRef) {
        if self
            .startup
            .lock()
            .expect("decoder startup")
            .packet(Instant::now())
        {
            Self::request_frame(upstream, packet);
        }
    }

    fn push(&self, upstream: &gst::Pad, caps: &gst::Caps, buffer: &gst::Buffer) {
        self.request_if_due(upstream, buffer);
        let sample = gst::Sample::builder().caps(caps).buffer(buffer).build();
        let _ = self
            .feed
            .emit_by_name::<gst::FlowReturn>("push-sample", &[&sample]);
    }
}

fn video_decoder(
    encoding: &str,
    deliver: impl Fn(VideoFrame) + Send + Sync + 'static,
) -> Result<gst::Bin, ()> {
    let chain = match encoding {
        "VP8" => "rtpvp8depay request-keyframe=true ! vp8dec",
        "AV1" => "rtpav1depay request-keyframe=true ! av1parse ! decodebin",
        _ => return Err(()),
    };
    let branch = gst::parse::bin_from_description(
        &format!("queue name=input leaky=downstream max-size-time=200000000 max-size-buffers=256 ! {chain} ! videoconvert name=convert"),
        false,
    )
    .map_err(|_| ())?;
    let sink = crate::playback::frame_callback(deliver).map_err(|_| ())?;
    sink.set_property("async", false);
    branch.add(&sink).map_err(|_| ())?;
    branch
        .by_name("convert")
        .ok_or(())?
        .link(&sink)
        .map_err(|_| ())?;
    let queue = branch.by_name("input").ok_or(())?;
    let ghost = gst::GhostPad::builder_with_target(&queue.static_pad("sink").ok_or(())?)
        .map_err(|_| ())?
        .name("sink")
        .build();
    branch.add_pad(&ghost).map_err(|_| ())?;
    Ok(branch)
}

fn attach_video(pipe: &gst::Pipeline, pad: &gst::Pad, branch: gst::Bin) -> Result<(), ()> {
    branch.set_property("name", branch_name(pad));
    let sink = branch.static_pad("sink").ok_or(())?;
    pipe.add(&branch).map_err(|_| ())?;
    pad.link(&sink).map_err(|_| ())?;
    branch.sync_state_with_parent().map_err(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selection_refresh_keeps_measurements_but_rewatch_starts_fresh() {
        let screens = Screens::default();
        let first = ("peer".into(), "track".into(), FrameSink::default());
        screens.select(vec![first.clone()]);
        screens.0.lock().unwrap().selected[0].stats.frame(640, 360);
        screens.select(vec![first]);
        assert_eq!(screens.stats()[0].1.width, 640);
        screens.select(vec![("peer".into(), "track".into(), FrameSink::default())]);
        let fresh = ScreenStats {
            quiet: super::super::Quiet::Idle,
            ..Default::default()
        };
        assert_eq!(screens.stats()[0].1, fresh);
        screens.select(vec![]);
        assert!(screens.stats().is_empty());
    }

    #[test]
    fn resuming_the_same_slot_rejects_frames_from_before_pause() {
        let screens = Screens::default();
        let sink = FrameSink::default();
        let key = ("PA_one".to_string(), "TR_share".to_string());
        screens.0.lock().unwrap().video.insert(0, Some(key.clone()));
        let select = || screens.select(vec![(key.0.clone(), key.1.clone(), sink.clone())]);
        let current = || screens.0.lock().unwrap().selected[0].key.clone();
        let frame = |n| VideoFrame {
            width: 1,
            height: 1,
            data: vec![n; 4],
        };
        select();
        let original = current();
        select();
        assert!(Arc::ptr_eq(&original, &current()));
        screens.select(vec![]);
        screens.deliver(0, &original, frame(1));
        select();
        screens.deliver(0, &original, frame(2));
        assert!(sink.lock().unwrap().is_none());
        assert_eq!(screens.stats()[0].1.decoded_frames, 0);
        screens.deliver(0, &current(), frame(3));
        assert_eq!(sink.lock().unwrap().take().unwrap().data, [3; 4]);
        assert_eq!(screens.stats()[0].1.decoded_frames, 1);
    }

    #[test]
    fn only_selected_video_publications_receive_frames_across_offer_changes() {
        ensure_gstreamer().unwrap();
        let screens = Screens::default();
        let one = FrameSink::default();
        let two = FrameSink::default();
        let extra = FrameSink::default();
        let offer = |track| {
            let sdp = format!(
                "v=0\r\nm=audio 9 RTP/AVP 111\r\nm=video 9 RTP/AVP 96\r\na=msid:PA_a|screen {track}\r\nm=video 9 RTP/AVP 96\r\na=ssrc:55 msid:PA_b|TR_b ignored\r\nm=video 9 RTP/AVP 96\r\na=msid:PA_c|TR_c\r\n"
            );
            screens.offer(&SDPMessage::parse_buffer(sdp.as_bytes()).unwrap());
        };
        let send = |line, id: &str, n| {
            let key = (format!("PA_{id}"), format!("TR_{id}"));
            let key = screens
                .0
                .lock()
                .unwrap()
                .selected
                .iter()
                .find(|r| *r.key == key)
                .map(|r| r.key.clone())
                .unwrap_or_else(|| Arc::new(key));
            screens.deliver(
                line,
                &key,
                VideoFrame {
                    width: 1,
                    height: 1,
                    data: vec![n; 4],
                },
            );
        };
        offer("TR_a");
        send(1, "a", 0);
        screens.select(vec![
            ("PA_a".into(), "TR_a".into(), one.clone()),
            ("PA_b".into(), "TR_b".into(), two.clone()),
            ("PA_c".into(), "TR_c".into(), extra.clone()),
        ]);
        send(1, "a", 1);
        send(1, "a", 2);
        send(2, "b", 3);
        send(3, "c", 4);
        send(0, "a", 5);
        send(2, "a", 6);
        offer("TR_new");
        send(1, "a", 7);
        screens.select(vec![]);
        send(2, "b", 8);
        assert_eq!(one.lock().unwrap().take().unwrap().data, [2; 4]);
        assert_eq!(two.lock().unwrap().take().unwrap().data, [3; 4]);
        assert!(extra.lock().unwrap().is_none());
    }

    #[test]
    fn reused_line_needs_the_replacement_ssrc() {
        ensure_gstreamer().unwrap();
        let routes = Screens::default();
        let old = ("PA_a".to_string(), "TR_old".to_string());
        let new = ("PA_b".to_string(), "TR_new".to_string());
        routes.select(vec![(new.0.clone(), new.1.clone(), FrameSink::default())]);
        routes.offer(&SDPMessage::parse_buffer(b"v=0\r\nm=video 9 RTP/AVP 102\r\na=msid:PA_b|TR_new\r\na=ssrc:17 cname:replacement\r\n").unwrap());
        let packet =
            |last: u8| gst::Buffer::from_slice([128u8, 102, 0, 0, 0, 0, 0, 0, 0, 0, 0, last]);
        assert!(routes.packet_key(0, Some(&old), &packet(16)).is_none());
        assert_eq!(
            routes.packet_key(0, Some(&old), &packet(17)).as_deref(),
            Some(&new)
        );
    }

    #[test]
    fn a_lost_resume_keyframe_retries_only_until_decode_or_the_retry_limit() {
        let start = Instant::now();
        let at = |seconds| start + Duration::from_secs(seconds);
        let mut pending = Startup::Preparing;
        assert!(pending.packet(start));
        for second in 0..=12 {
            assert_eq!(pending.packet(at(second)), matches!(second, 1 | 3 | 7));
        }
        pending.decoded();
        assert!(!pending.packet(at(100)));
        let mut resumed = Startup::new(start);
        assert!(resumed.packet(at(20)));
        assert!(!resumed.packet(at(20)));
        resumed.decoded();
        assert!(!resumed.packet(at(22)));
        assert!(!resumed.packet(at(100)));
    }

    #[test]
    fn isolated_decoder_forwards_keyframe_requests_to_the_upstream_pad() {
        ensure_gstreamer().unwrap();
        let upstream = gst::Pad::builder(gst::PadDirection::Sink).build();
        let source = gst::Pad::builder(gst::PadDirection::Src).build();
        upstream.set_active(true).unwrap();
        source.set_active(true).unwrap();
        source.link(&upstream).unwrap();
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        source.add_probe(gst::PadProbeType::EVENT_UPSTREAM, move |_, info| {
            if let Some(request) = info
                .event()
                .and_then(|event| event.structure())
                .filter(|s| s.name() == "GstForceKeyUnit")
            {
                let _ = tx.try_send((
                    request.get::<u32>("ssrc").ok(),
                    request.get::<u32>("payload").ok(),
                    request.get::<bool>("all-headers").ok(),
                ));
            }
            gst::PadProbeReturn::Ok
        });
        let decoder = Decoder::new("VP8", &upstream, |_| {}).unwrap();
        // Ask on the first packet even before the depayloader detects loss.
        let packet = gst::Buffer::from_slice([128u8, 224, 0, 0, 0, 0, 0, 0, 1, 2, 3, 4]);
        decoder.request_if_due(&upstream, &packet);
        assert_eq!(
            rx.recv_timeout(Duration::from_secs(2)).unwrap(),
            (Some(0x01020304), Some(96), Some(false))
        );
        // Simulate no response to the initial request, then a decoded frame.
        *decoder.startup.lock().unwrap() = Startup::new(Instant::now() - Duration::from_secs(2));
        let packet = gst::Buffer::from_slice([128u8, 98, 0, 0, 0, 0, 0, 0, 4, 3, 2, 1]);
        decoder.request_if_due(&upstream, &packet);
        assert_eq!(
            rx.recv_timeout(Duration::from_secs(2)).unwrap(),
            (Some(0x04030201), Some(98), Some(false))
        );
        decoder.startup.lock().unwrap().decoded();
        decoder.request_if_due(&upstream, &packet);
        assert!(rx.try_recv().is_err());
        let request = gst::event::CustomUpstream::new(gst::Structure::new_empty("GstForceKeyUnit"));
        let _ = decoder.feed.static_pad("src").unwrap().send_event(request);
        rx.recv_timeout(Duration::from_secs(2)).unwrap();
        upstream.set_active(false).unwrap();
        source.set_active(false).unwrap();
    }

    #[test]
    fn isolated_video_accepts_only_supported_rtp() {
        ensure_gstreamer().unwrap();
        let caps = gst::Caps::builder("application/x-rtp")
            .field("encoding-name", "H264")
            .build();
        assert!(codec(&caps).is_none());
        let mut allowed = gst::Caps::new_empty();
        append_codecs(allowed.make_mut());
        for encoding in ["VP8", "AV1"] {
            if !allowed
                .iter()
                .any(|item| item.get::<&str>("encoding-name").ok() == Some(encoding))
            {
                continue;
            }
            let chain = if encoding == "VP8" {
                "vp8enc deadline=1 ! rtpvp8pay"
            } else if crate::broadcast::group_av1_available() {
                "videoconvert ! video/x-raw,format=NV12 ! nvav1enc ! av1parse ! rtpav1pay"
            } else {
                continue;
            };
            let (tx, rx) = std::sync::mpsc::sync_channel(1);
            // Pace the 400 ms fixture like live RTP. Bursting it into the
            // 200 ms leaky queue can evict the only keyframe before decode.
            let pipe = gst::parse::launch(&format!("videotestsrc is-live=true num-buffers=12 pattern=red ! video/x-raw,width=320,height=240,format=I420,framerate=30/1 ! {chain} ! identity ! fakesink name=out sync=false")).unwrap().downcast::<gst::Pipeline>().unwrap();
            let pad = pipe.by_name("out").unwrap().static_pad("sink").unwrap();
            let decoder = Decoder::new(encoding, &pad, move |frame| {
                let _ = tx.try_send(frame);
            })
            .unwrap();
            pad.add_probe(gst::PadProbeType::BUFFER, move |pad, info| {
                let caps = pad.current_caps().unwrap();
                assert_eq!(codec(&caps), Some(encoding));
                decoder.push(pad, &caps, info.buffer().unwrap());
                gst::PadProbeReturn::Ok
            });
            pipe.set_state(gst::State::Playing).unwrap();
            let result = rx.recv_timeout(Duration::from_secs(5));
            pipe.set_state(gst::State::Null).unwrap();
            let frame = result.expect(encoding);
            assert_eq!((frame.width, frame.height), (320, 240));
            assert!(frame.data[0] > 200 && frame.data[1] < 50);
        }
    }

    #[test]
    fn a_viewer_joining_mid_gop_recovers_after_the_startup_request_is_lost() {
        ensure_gstreamer().unwrap();
        let pipe = gst::parse::launch(
            "videotestsrc is-live=true pattern=red ! video/x-raw,width=160,height=96,framerate=15/1 ! vp8enc name=enc deadline=1 keyframe-max-dist=1000 ! rtpvp8pay ! identity ! fakesink name=out sync=false",
        ).unwrap().downcast::<gst::Pipeline>().unwrap();
        // Join after the first keyframe. Suppress feedback during startup
        // so only a later request can reach the encoder.
        let encoded = pipe.by_name("enc").unwrap().static_pad("src").unwrap();
        let first = std::sync::atomic::AtomicBool::new(true);
        encoded.add_probe(gst::PadProbeType::BUFFER, move |_, _| {
            if first.swap(false, std::sync::atomic::Ordering::Relaxed) {
                gst::PadProbeReturn::Drop
            } else {
                gst::PadProbeReturn::Ok
            }
        });
        let input = pipe.by_name("out").unwrap().static_pad("sink").unwrap();
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        // Start the loss window on the first request. Slow pipeline
        // setup must not let the initial request through.
        let first_request = std::sync::OnceLock::new();
        let (sent, requests) = std::sync::mpsc::channel();
        input.add_probe(gst::PadProbeType::EVENT_UPSTREAM, move |_, info| {
            if info
                .event()
                .and_then(|e| e.structure())
                .is_some_and(|s| s.name() == "GstForceKeyUnit")
            {
                if first_request.get_or_init(Instant::now).elapsed() < Duration::from_millis(800) {
                    // The Rust probe consumes this event. Returning Drop
                    // makes GStreamer 1.22 unref the cleared event again.
                    return gst::PadProbeReturn::Handled;
                }
                let _ = sent.send(());
            }
            gst::PadProbeReturn::Ok
        });
        let decoder = Decoder::new("VP8", &input, move |frame| {
            let _ = tx.try_send(frame);
        })
        .unwrap();
        input.add_probe(gst::PadProbeType::BUFFER, move |pad, info| {
            decoder.push(pad, &pad.current_caps().unwrap(), info.buffer().unwrap());
            gst::PadProbeReturn::Ok
        });
        pipe.set_state(gst::State::Playing).unwrap();
        let result = rx.recv_timeout(Duration::from_secs(6));
        pipe.set_state(gst::State::Null).unwrap();
        requests
            .try_recv()
            .expect("a later request reached the upstream pad");
        let frame = result.expect("decoded after the replacement keyframe");
        assert!(frame.data[0] > 200 && frame.data[1] < 50);
    }

    #[test]
    fn vp8_decoder_returns_packed_rgba_without_a_display() {
        ensure_gstreamer().unwrap();
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        let decoder = video_decoder("VP8", move |frame| {
            let _ = tx.try_send(frame);
        })
        .unwrap();
        let source = gst::parse::bin_from_description("videotestsrc num-buffers=3 pattern=red ! video/x-raw,width=160,height=90 ! vp8enc deadline=1 ! rtpvp8pay",true).unwrap();
        let pipe = gst::Pipeline::new();
        pipe.add_many([&source, &decoder]).unwrap();
        source.link(&decoder).unwrap();
        pipe.set_state(gst::State::Playing).unwrap();
        let result = rx.recv_timeout(Duration::from_secs(5));
        pipe.set_state(gst::State::Null).unwrap();
        let frame = result.unwrap();
        assert_eq!(
            (frame.width, frame.height, frame.data.len()),
            (160, 90, 160 * 90 * 4)
        );
        assert!(frame.data[0] > 200 && frame.data[1] < 50 && frame.data[2] < 50);
    }
}
