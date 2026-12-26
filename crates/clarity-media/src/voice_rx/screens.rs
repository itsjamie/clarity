use super::*;
use crate::{FrameSink, VideoFrame, repair::Pictures};

type Selection = (String, String, FrameSink);
type Publication = (String, String);

struct Route {
    // The allocation identifies one uninterrupted delivery period. A
    // resumed publication can reuse both IDs and the desktop frame slot.
    key: Arc<Publication>,
    sink: FrameSink,
    stats: metrics::Interval,
    decoder: Arc<Mutex<Decoding>>,
}

/// What decodes a route, with the pad and the encoding that it is for. It ends
/// with the route. WebRTC keeps every pad until the call ends, and gives a
/// screen another one after each pause.
type Decoding = Option<(
    gst::glib::WeakRef<gst::Pad>,
    &'static str,
    Arc<Pictures>,
    Option<Result<Decoder, ()>>,
)>;

/// Where packets wait for a decoder. The jitter buffer hands on the first
/// 200 ms of a stream at once, while the decoder is still being made. Without
/// the room for them the whole picture is lost, and nothing can be shown until
/// the next one.
const WAITING: &str =
    "queue name=input leaky=downstream max-size-time=1000000000 max-size-buffers=0";

/// Video bindings are the intersection of explicit selections and SDP.
/// Select keeps the first [`clarity_protocol::SCREEN_WATCH_LIMIT`] routes
/// and preserves a retained route only for the same publication and sink.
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
    /// A direct transport belongs to exactly one sender and selection.
    /// Its media-line owner comes from the grant, never the remote SDP.
    pub(super) fn direct(&self, peer: &str, track: &str) {
        self.0
            .lock()
            .expect("screen routes")
            .video
            .insert(0, Some((peer.into(), track.into())));
    }

    pub(super) fn direct_sources(&self, message: &SDPMessage) {
        self.0.lock().expect("screen routes").sources = sources(message, "video");
    }

    pub(super) fn select(&self, mut selected: Vec<Selection>) {
        selected.truncate(clarity_protocol::SCREEN_WATCH_LIMIT);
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
                        decoder: Default::default(),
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
            .map(|r| {
                let stats = ScreenStats {
                    unseen: r.sink.is_unseen(),
                    ..r.stats.sample()
                };
                (r.key.1.clone(), stats)
            })
            .collect()
    }

    #[cfg(test)]
    pub(super) fn decoder(&self) -> Option<gst::Pipeline> {
        let routes = self.0.lock().unwrap();
        let decoder = routes.selected.first()?.decoder.lock().unwrap();
        let (.., decoder) = decoder.as_ref()?;
        Some(decoder.as_ref()?.as_ref().ok()?.pipe.clone())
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

    /// Whether this RTP source sends pictures.
    pub(super) fn sends(&self, source: u32) -> bool {
        let routes = self.0.lock().expect("screen routes");
        routes.sources.iter().any(|(_, ssrc)| *ssrc == source)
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
            route.sink.put(frame);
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
        let branch = self.branch(line, key);
        Some(branch.and_then(|branch| attach_video(pipe, pad, branch)))
    }

    /// Takes the packets of a pad that belongs to this line.
    fn branch(&self, line: u32, key: Option<Publication>) -> Result<gst::Bin, ()> {
        // Queue before decoder construction so slow plugin startup cannot
        // hold up the WebRTC streaming thread. Identity flattens RTP lists.
        let branch = gst::parse::bin_from_description(
            &format!("{WAITING} ! identity ! fakesink name=drain async=false sync=false"),
            true,
        )
        .map_err(|_| ())?;
        let drain = branch.by_name("drain").ok_or(())?;
        let input = drain.static_pad("sink").ok_or(())?;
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
        input.add_probe(gst::PadProbeType::BUFFER, move |pad, info| {
            if let Some(buffer) = info.buffer()
                && let Some(caps) = pad.current_caps()
            {
                routes.decode(line, key.as_ref(), pad, &caps, buffer);
            }
            gst::PadProbeReturn::Ok
        });
        Ok(branch)
    }

    /// Takes one packet that came from this pad.
    fn decode(
        &self,
        line: u32,
        initial: Option<&(String, String)>,
        pad: &gst::Pad,
        caps: &gst::Caps,
        packet: &gst::Buffer,
    ) {
        let (Some(encoding), Some((id, sink, decoder))) =
            (codec(caps), self.packet_route(line, initial, packet))
        else {
            return;
        };
        let mut decoder = decoder.lock().expect("screen decoder");
        if decoder.as_ref().is_some_and(|(from, codec, _, branch)| {
            *codec != encoding
                || from.upgrade().as_ref() != Some(pad)
                || branch.is_some() && sink.is_unseen()
        }) {
            *decoder = None;
        }
        let (.., pictures, branch) = decoder.get_or_insert_with(|| {
            (
                pad.downgrade(),
                encoding,
                Pictures::new(Duration::ZERO),
                None,
            )
        });
        if !pictures.rests(&sink, pad, packet)
            && let Ok(branch) = branch.get_or_insert_with(|| {
                let routes = self.clone();
                Decoder::new(encoding, pictures, move |frame| {
                    routes.deliver(line, &id, frame)
                })
            })
        {
            branch.push(pad, caps, packet);
        }
    }

    fn packet_route(
        &self,
        line: u32,
        initial: Option<&(String, String)>,
        buffer: &gst::BufferRef,
    ) -> Option<(Arc<Publication>, FrameSink, Arc<Mutex<Decoding>>)> {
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
            .map(|r| (r.key.clone(), r.sink.clone(), r.decoder.clone()))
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

// Video has a separate bus so decoder or format failures never stop voice.
struct Decoder {
    pipe: gst::Pipeline,
    feed: gst::Element,
    pictures: Arc<Pictures>,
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
        pictures: &Arc<Pictures>,
        deliver: impl Fn(VideoFrame) + Send + Sync + 'static,
    ) -> Result<Self, ()> {
        let pipe = gst::Pipeline::new();
        let feed = gst::parse::launch(
            "appsrc is-live=true format=time max-bytes=0 max-time=1000000000 leaky-type=downstream",
        )
        .map_err(|_| ())?;
        let decoder = video_decoder(encoding, deliver)?;
        let input = decoder
            .by_name("decoder")
            .and_then(|e| e.static_pad("sink"));
        pictures.guard(&input.ok_or(())?);
        pipe.add_many([&feed, decoder.upcast_ref()])
            .map_err(|_| ())?;
        feed.link(&decoder).map_err(|_| ())?;
        let branch = Self {
            pipe,
            feed,
            pictures: pictures.clone(),
        };
        branch
            .pipe
            .bus()
            .ok_or(())?
            .set_sync_handler(|_, _| gst::BusSyncReply::Drop);
        branch.pipe.set_state(gst::State::Playing).map_err(|_| ())?;
        Ok(branch)
    }

    fn push(&self, upstream: &gst::Pad, caps: &gst::Caps, buffer: &gst::Buffer) {
        self.pictures.packet(upstream, buffer);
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
        "VP8" => "rtpvp8depay ! vp8dec name=decoder",
        "AV1" => "rtpav1depay ! av1parse ! decodebin name=decoder",
        _ => return Err(()),
    };
    let branch = gst::parse::bin_from_description(
        &format!("{WAITING} ! {chain} ! videoconvert name=convert"),
        false,
    )
    .map_err(|_| ())?;
    let colors = crate::colors::Assumed::in_a_call();
    for element in branch.iterate_elements().into_iter().flatten() {
        colors.prepare(&element);
    }
    branch.connect_deep_element_added(move |_, _, child| colors.prepare(child));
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
    fn four_watches_keep_their_routes_and_a_fifth_can_replace_one() {
        let screens = Screens::default();
        let choices: Vec<_> = (0..5)
            .map(|n| {
                (
                    format!("peer{n}"),
                    format!("track{n}"),
                    FrameSink::default(),
                )
            })
            .collect();
        let tracks = || {
            screens
                .stats()
                .into_iter()
                .map(|(id, _)| id)
                .collect::<Vec<_>>()
        };
        screens.select(choices.clone());
        assert_eq!(tracks(), ["track0", "track1", "track2", "track3"]);
        screens.select(choices[1..].to_vec());
        assert_eq!(tracks(), ["track1", "track2", "track3", "track4"]);
    }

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
            data: vec![n; 4].into(),
        };
        select();
        let original = current();
        select();
        assert!(Arc::ptr_eq(&original, &current()));
        screens.select(vec![]);
        screens.deliver(0, &original, frame(1));
        select();
        screens.deliver(0, &original, frame(2));
        assert!(!sink.is_unread());
        assert_eq!(screens.stats()[0].1.decoded_frames, 0);
        screens.deliver(0, &current(), frame(3));
        assert_eq!(*sink.take().unwrap().data, [3; 4]);
        assert_eq!(screens.stats()[0].1.decoded_frames, 1);
    }

    #[test]
    fn only_selected_video_publications_receive_frames_across_offer_changes() {
        ensure_gstreamer().unwrap();
        let screens = Screens::default();
        let one = FrameSink::default();
        let two = FrameSink::default();
        let three = FrameSink::default();
        let four = FrameSink::default();
        let extra = FrameSink::default();
        let offer = |track| {
            let sdp = format!(
                "v=0\r\nm=audio 9 RTP/AVP 111\r\n\
                 m=video 9 RTP/AVP 96\r\na=msid:PA_a|screen {track}\r\n\
                 m=video 9 RTP/AVP 96\r\na=ssrc:55 msid:PA_b|TR_b ignored\r\n\
                 m=video 9 RTP/AVP 96\r\na=msid:PA_c|TR_c\r\n\
                 m=video 9 RTP/AVP 96\r\na=msid:PA_d|TR_d\r\n\
                 m=video 9 RTP/AVP 96\r\na=msid:PA_e|TR_e\r\n"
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
                    data: vec![n; 4].into(),
                },
            );
        };
        offer("TR_a");
        send(1, "a", 0);
        screens.select(vec![
            ("PA_a".into(), "TR_a".into(), one.clone()),
            ("PA_b".into(), "TR_b".into(), two.clone()),
            ("PA_d".into(), "TR_d".into(), three.clone()),
            ("PA_e".into(), "TR_e".into(), four.clone()),
            ("PA_c".into(), "TR_c".into(), extra.clone()),
        ]);
        send(1, "a", 1);
        send(1, "a", 2);
        send(2, "b", 3);
        send(3, "c", 4);
        send(4, "d", 9);
        send(5, "e", 10);
        send(0, "a", 5);
        send(2, "a", 6);
        offer("TR_new");
        send(1, "a", 7);
        screens.select(vec![]);
        send(2, "b", 8);
        assert_eq!(*one.take().unwrap().data, [2; 4]);
        assert_eq!(*two.take().unwrap().data, [3; 4]);
        assert_eq!(*three.take().unwrap().data, [9; 4]);
        assert_eq!(*four.take().unwrap().data, [10; 4]);
        assert!(!extra.is_unread());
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
        assert!(routes.packet_route(0, Some(&old), &packet(16)).is_none());
        let (key, ..) = routes.packet_route(0, Some(&old), &packet(17)).unwrap();
        assert_eq!(*key, new);
    }

    #[test]
    fn a_screen_has_one_decoder_until_its_pad_or_encoding_changes() {
        crate::ensure_gstreamer().unwrap();
        let screens = Screens::default();
        let key = ("PA_one".to_string(), "TR_share".to_string());
        screens.0.lock().unwrap().video.insert(0, Some(key.clone()));
        screens.select(vec![(key.0.clone(), key.1.clone(), FrameSink::default())]);
        let decoder = |pad: &gst::Pad, encoding: &str| {
            let caps = gst::Caps::builder("application/x-rtp")
                .field("media", "video")
                .field("encoding-name", encoding)
                .field("clock-rate", 90000i32)
                .build();
            let packet = gst::Buffer::from_slice([128u8, 96, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1]);
            screens.decode(0, Some(&key), pad, &caps, &packet);
            screens.decoder()
        };
        let (pad, next) = (
            gst::Pad::new(gst::PadDirection::Sink),
            gst::Pad::new(gst::PadDirection::Sink),
        );
        let first = decoder(&pad, "VP8").unwrap();
        assert_eq!(decoder(&pad, "VP8").unwrap(), first);
        let second = decoder(&next, "VP8").unwrap();
        assert_ne!(second, first);
        // Even without an AV1 depayloader, switching codecs must retire VP8.
        let mut allowed = gst::Caps::new_empty();
        append_codecs(allowed.make_mut());
        let av1 = decoder(&next, "AV1");
        if allowed
            .iter()
            .any(|item| item.get::<&str>("encoding-name").ok() == Some("AV1"))
        {
            assert!(av1.is_some(), "advertised AV1 decoder failed to start");
        }
        assert_ne!(av1.as_ref(), Some(&second));
        assert_ne!(decoder(&next, "VP8").unwrap(), second);
        screens.select(vec![]);
    }

    /// Sends 15 large pictures of half a second at once. Only the first one is
    /// whole by itself. All of them have left when this returns.
    fn burst(sink: &impl IsA<gst::Element>) -> gst::Pipeline {
        let pipe = gst::parse::launch("videotestsrc num-buffers=15 pattern=snow ! video/x-raw,width=320,height=240,framerate=30/1 ! vp8enc deadline=1 target-bitrate=8000000 keyframe-max-dist=1000 ! rtpvp8pay ! identity name=out").unwrap().downcast::<gst::Pipeline>().unwrap();
        let out = pipe.by_name("out").unwrap();
        pipe.add(sink).unwrap();
        out.link(sink).unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        let end = gst::PadProbeType::EVENT_DOWNSTREAM;
        out.static_pad("src")
            .unwrap()
            .add_probe(end, move |_, info| {
                if info
                    .event()
                    .is_some_and(|e| e.type_() == gst::EventType::Eos)
                {
                    let _ = tx.send(());
                }
                gst::PadProbeReturn::Ok
            });
        pipe.set_state(gst::State::Playing).unwrap();
        rx.recv_timeout(Duration::from_secs(5)).unwrap();
        pipe
    }

    #[test]
    fn the_start_of_a_stream_waits_until_its_decoder_is_made() {
        ensure_gstreamer().unwrap();
        let screens = Screens::default();
        let key = ("PA_one".to_string(), "TR_share".to_string());
        screens.0.lock().unwrap().video.insert(0, Some(key.clone()));
        screens.select(vec![(key.0.clone(), key.1.clone(), FrameSink::default())]);
        let decoder = screens.0.lock().unwrap().selected[0].decoder.clone();
        let making = decoder.lock().unwrap();
        let pipe = burst(&screens.branch(0, Some(key)).unwrap());
        drop(making);
        let (end, mut seen) = (Instant::now() + Duration::from_secs(5), 0);
        while seen < 15 {
            assert!(Instant::now() < end, "only {seen} pictures came");
            std::thread::sleep(Duration::from_millis(5));
            seen += screens.stats()[0].1.decoded_frames;
        }
        pipe.set_state(gst::State::Null).unwrap();
    }

    #[test]
    fn a_decoder_that_stops_for_a_moment_loses_nothing() {
        ensure_gstreamer().unwrap();
        let sink = gst::ElementFactory::make("fakesink").build().unwrap();
        let input = sink.static_pad("sink").unwrap();
        // It stops with every picture until somebody takes that.
        let (tx, rx) = std::sync::mpsc::sync_channel(0);
        let decoder = Decoder::new("VP8", &Pictures::new(Duration::ZERO), move |_| {
            let _ = tx.send(());
        })
        .unwrap();
        // At first it takes no packets at all.
        let feed = decoder.feed.clone();
        let out = feed.static_pad("src").unwrap();
        let stop = gst::PadProbeType::BLOCK_DOWNSTREAM;
        let stop = out.add_probe(stop, |_, _| gst::PadProbeReturn::Ok);
        input.add_probe(gst::PadProbeType::BUFFER, move |pad, info| {
            decoder.push(pad, &pad.current_caps().unwrap(), info.buffer().unwrap());
            gst::PadProbeReturn::Ok
        });
        let pipe = burst(&sink);
        out.remove_probe(stop.unwrap());
        while feed.property::<u64>("current-level-buffers") > 0 {
            std::thread::sleep(Duration::from_millis(1));
        }
        for picture in 0..15 {
            let came = rx.recv_timeout(Duration::from_secs(5));
            assert!(came.is_ok(), "only {picture} pictures came");
        }
        pipe.set_state(gst::State::Null).unwrap();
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
        let pictures = Pictures::new(Duration::ZERO);
        let decoder = Decoder::new("VP8", &pictures, |_| {}).unwrap();
        // Ask on the first packet even before the depayloader detects loss.
        let packet = gst::Buffer::from_slice([128u8, 224, 0, 0, 0, 0, 0, 0, 1, 2, 3, 4]);
        let caps = gst::Caps::builder("application/x-rtp")
            .field("media", "video")
            .field("encoding-name", "VP8")
            .field("clock-rate", 90000i32)
            .build();
        decoder.push(&upstream, &caps, &packet);
        assert_eq!(
            rx.recv_timeout(Duration::from_secs(2)).unwrap(),
            (Some(0x01020304), Some(96), Some(false))
        );
        // Simulate no response to the initial request, then a whole frame.
        std::thread::sleep(crate::repair::PATIENCE);
        let packet = gst::Buffer::from_slice([128u8, 98, 0, 0, 0, 0, 0, 0, 4, 3, 2, 1]);
        decoder.push(&upstream, &caps, &packet);
        assert_eq!(
            rx.recv_timeout(Duration::from_secs(2)).unwrap(),
            (Some(0x04030201), Some(98), Some(false))
        );
        let input = decoder.pipe.by_name("decoder").unwrap();
        let input = input.static_pad("sink").unwrap();
        // It gets no further than the gate, because this is no real frame.
        input.add_probe(gst::PadProbeType::BUFFER, |_, _| {
            gst::PadProbeReturn::Handled
        });
        // The gate lets nothing through before it knows the format.
        input.send_event(gst::event::StreamStart::new("screen"));
        let format = gst::Caps::new_empty_simple("video/x-vp8");
        input.send_event(gst::event::Caps::new(&format));
        input.chain(gst::Buffer::new()).unwrap();
        std::thread::sleep(crate::repair::PATIENCE);
        decoder.push(&upstream, &caps, &packet);
        assert!(rx.try_recv().is_err());
        let request = gst::event::CustomUpstream::new(gst::Structure::new_empty("GstForceKeyUnit"));
        let _ = input.push_event(request);
        decoder.push(&upstream, &caps, &packet);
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
            let pipe = gst::parse::launch(&format!("videotestsrc is-live=true num-buffers=12 pattern=red ! video/x-raw,width=320,height=240,format=I420,framerate=30/1,colorimetry=bt709 ! {chain} ! identity ! fakesink name=out sync=false")).unwrap().downcast::<gst::Pipeline>().unwrap();
            let pad = pipe.by_name("out").unwrap().static_pad("sink").unwrap();
            let pictures = Pictures::new(Duration::ZERO);
            let decoder = Decoder::new(encoding, &pictures, move |frame| {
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
            // Read as BT.601, which so few lines suggest, it would be (232, 0, 2) at best.
            let color = &frame.data[..3];
            assert!(color[0] > 248 && color[1] < 8 && color[2] < 8, "{color:?}");
        }
    }

    /// A decoder can take half a second to start, and a busy computer stops one for a moment.
    #[test]
    fn nothing_that_waits_for_a_late_decoder_is_lost() {
        ensure_gstreamer().unwrap();
        // 800 ms of many small packets. Only the first picture is whole.
        let pipe = gst::parse::launch(
            "videotestsrc num-buffers=24 pattern=snow ! video/x-raw,width=320,height=240,framerate=30/1 ! vp8enc deadline=1 keyframe-max-dist=1000 ! rtpvp8pay mtu=100 ! identity ! fakesink name=out sync=false",
        ).unwrap().downcast::<gst::Pipeline>().unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        let pictures = Pictures::new(Duration::ZERO);
        let decoder = Decoder::new("VP8", &pictures, move |_| {
            let _ = tx.send(());
        })
        .unwrap();
        let input = decoder.pipe.by_name("decoder").unwrap();
        let input = input.static_pad("sink").unwrap();
        let late = input.add_probe(gst::PadProbeType::BLOCK_DOWNSTREAM, |_, _| {
            gst::PadProbeReturn::Ok
        });
        let out = pipe.by_name("out").unwrap().static_pad("sink").unwrap();
        out.add_probe(gst::PadProbeType::BUFFER, move |pad, info| {
            decoder.push(pad, &pad.current_caps().unwrap(), info.buffer().unwrap());
            gst::PadProbeReturn::Ok
        });
        pipe.set_state(gst::State::Playing).unwrap();
        let patience = gst::ClockTime::from_seconds(5);
        let end = pipe.bus().unwrap();
        let end = end.timed_pop_filtered(patience, &[gst::MessageType::Eos]);
        assert!(end.is_some(), "all packets are there");
        input.remove_probe(late.unwrap());
        for picture in 0..24 {
            let shown = rx.recv_timeout(Duration::from_secs(5));
            assert!(shown.is_ok(), "picture {picture}");
        }
        pipe.set_state(gst::State::Null).unwrap();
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
        let pictures = Pictures::new(Duration::ZERO);
        let decoder = Decoder::new("VP8", &pictures, move |frame| {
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
