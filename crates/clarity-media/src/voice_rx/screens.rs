use super::*;
use crate::{FrameSink, VideoFrame};

type Selection = (String, String, FrameSink);

/// Video bindings are the intersection of explicit selections and SDP.
/// A new offer replaces all media-line identities. Stop, source changes
/// and leaving revoke delivery immediately, including queued decoder output.
#[derive(Clone, Default)]
pub(super) struct Screens(Arc<Mutex<Routes>>);

#[derive(Default)]
struct Routes {
    selected: Vec<(Selection, metrics::Interval)>,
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

impl Screens {
    pub(super) fn select(&self, mut selected: Vec<Selection>) {
        selected.truncate(2);
        let mut routes = self.0.lock().expect("screen routes");
        let mut old = std::mem::take(&mut routes.selected);
        routes.selected = selected
            .into_iter()
            .map(|selection| {
                let counter = old
                    .iter()
                    .position(|((p, t, sink), _)| {
                        p == &selection.0 && t == &selection.1 && Arc::ptr_eq(sink, &selection.2)
                    })
                    .map(|index| old.swap_remove(index).1)
                    .unwrap_or_default();
                (selection, counter)
            })
            .collect();
    }

    pub(super) fn stats(&self) -> Vec<(String, ScreenStats)> {
        self.0
            .lock()
            .expect("screen routes")
            .selected
            .iter_mut()
            .map(|((_, sid, _), stats)| (sid.clone(), stats.sample()))
            .collect()
    }

    pub(super) fn offer(&self, message: &SDPMessage) {
        let video = message
            .medias()
            .enumerate()
            .filter_map(|(line, media)| {
                if media.media() != Some("video") {
                    return None;
                }
                let track = publication(media);
                Some((line as u32, track))
            })
            .collect();
        self.0.lock().expect("screen routes").video = video;
    }

    fn deliver(&self, line: u32, key: &(String, String), frame: VideoFrame) {
        let mut routes = self.0.lock().expect("screen routes");
        if routes.video.get(&line).and_then(Option::as_ref) != Some(key) {
            return;
        }
        if let Some(((_, _, sink), stats)) = routes
            .selected
            .iter_mut()
            .find(|((p, t, _), _)| p == &key.0 && t == &key.1)
        {
            stats.frame(frame.width, frame.height);
            if let Ok(mut slot) = sink.try_lock() {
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
        if let Some(track) = key.clone() {
            let monitor = self.clone();
            metrics::probe(pad, move |packet| {
                let mut routes = monitor.0.lock().expect("screen routes");
                if routes.video.get(&line).and_then(Option::as_ref) == Some(&track)
                    && let Some((_, stats)) = routes
                        .selected
                        .iter_mut()
                        .find(|((p, t, _), _)| p == &track.0 && t == &track.1)
                {
                    stats.packet(packet);
                }
            });
        }
        let routes = self.clone();
        let decoder =
            key.and_then(|key| video_decoder(move |frame| routes.deliver(line, &key, frame)).ok());
        Some(attach_video(pipe, pad, decoder))
    }
}

fn video_decoder(deliver: impl Fn(VideoFrame) + Send + Sync + 'static) -> Result<gst::Bin, ()> {
    let branch = gst::parse::bin_from_description(
        "queue name=input leaky=downstream max-size-time=200000000 max-size-buffers=24 \
         ! rtpvp8depay ! vp8dec ! videoconvert name=convert",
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

fn attach_video(pipe: &gst::Pipeline, pad: &gst::Pad, decoder: Option<gst::Bin>) -> Result<(), ()> {
    let branch = match decoder {
        Some(bin) => bin,
        None => gst::parse::bin_from_description("fakesink async=false sync=false", true)
            .map_err(|_| ())?,
    };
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
        screens.0.lock().unwrap().selected[0].1.frame(640, 360);
        screens.select(vec![first]);
        assert_eq!(screens.stats()[0].1.width, 640);
        screens.select(vec![("peer".into(), "track".into(), FrameSink::default())]);
        assert_eq!(screens.stats()[0].1, ScreenStats::default());
        screens.select(vec![]);
        assert!(screens.stats().is_empty());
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
            screens.deliver(
                line,
                &(format!("PA_{id}"), format!("TR_{id}")),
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
    fn vp8_decoder_returns_packed_rgba_without_a_display() {
        ensure_gstreamer().unwrap();
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        let decoder = video_decoder(move |frame| {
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
