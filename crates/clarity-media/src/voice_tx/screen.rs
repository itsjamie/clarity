use super::*;
use crate::{
    CaptureStream, SourceConfig,
    broadcast::{build_source_head, wire_caps_notify},
};

const ERROR: &str = "Screen capture unavailable";

/// The source has its own bus. A window disappearing must not stop the
/// microphone's pipeline. Only the latest raw frames cross into the encoder.
/// Pause closes both the input and RTP gates. Drop retires the branch
/// before releasing the capture grant, including on a cancelled offer.
pub struct ScreenSender {
    capture: gst::Pipeline,
    _grant: Option<CaptureStream>,
    parent: gst::Bin,
    branch: gst::Bin,
    gate: gst::Element,
    peer: gst::Element,
    pad: gst::Pad,
    loss: Mutex<mpsc::UnboundedReceiver<crate::BroadcastEvent>>,
}

impl ScreenSender {
    pub fn pause(&self, paused: bool) {
        self.gate.set_property("drop", paused);
    }

    pub fn lost(&self) -> bool {
        self.loss.lock().expect("screen events").try_recv().is_ok()
            || self.capture.bus().is_some_and(|bus| {
                bus.pop_filtered(&[gst::MessageType::Error, gst::MessageType::Eos])
                    .is_some()
            })
    }
}

impl Drop for ScreenSender {
    fn drop(&mut self) {
        self.pause(true);
        self.pad
            .property::<rtc::WebRTCRTPTransceiver>("transceiver")
            .set_property("direction", rtc::WebRTCRTPTransceiverDirection::Inactive);
        if let Some(src) = self.pad.peer() {
            let _ = src.unlink(&self.pad);
        }
        self.peer.release_request_pad(&self.pad);
        let _ = self.branch.set_state(gst::State::Null);
        let _ = self.parent.remove(&self.branch);
        let _ = self.capture.set_state(gst::State::Null);
    }
}

impl VoicePublisher {
    pub async fn start_screen(
        &self,
        source: SourceConfig,
        motion: bool,
    ) -> Result<(ScreenSender, String), String> {
        if matches!(source, SourceConfig::Idle)
            || self
                .peer
                .property::<rtc::WebRTCPeerConnectionState>("connection-state")
                != rtc::WebRTCPeerConnectionState::Connected
        {
            return Err(ERROR.into());
        }
        let (events, loss) = mpsc::unbounded_channel();
        let fps = if motion { 60 } else { 30 };
        let (head, grant) = build_source_head(source, fps, &events).map_err(|_| ERROR)?;
        let capture = gst::parse::launch(
            "queue name=raw max-size-buffers=2 leaky=downstream \
             ! videoconvert ! videoscale ! videorate ! capsfilter name=normalize \
             ! appsink name=frames sync=false max-buffers=1 drop=true emit-signals=true",
        )
        .map_err(|_| ERROR)?
        .downcast::<gst::Pipeline>()
        .map_err(|_| ERROR)?;
        capture.add_many(&head).map_err(|_| ERROR)?;
        gst::Element::link_many(&head).map_err(|_| ERROR)?;
        head.last()
            .ok_or(ERROR)?
            .link(&capture.by_name("raw").ok_or(ERROR)?)
            .map_err(|_| ERROR)?;
        wire_caps_notify(
            &head,
            &capture.by_name("normalize").ok_or(ERROR)?,
            "I420",
            (1920, 1080),
            fps,
        )
        .map_err(|_| ERROR)?;
        let branch = gst::parse::bin_from_description(
            "appsrc name=feed is-live=true format=time do-timestamp=true max-buffers=2 leaky-type=downstream \
             ! vp8enc name=encoder deadline=1 cpu-used=8 threads=4 end-usage=cbr keyframe-max-dist=60 \
             ! rtpvp8pay pt=96 picture-id-mode=15-bit \
             ! application/x-rtp,media=video,encoding-name=VP8,clock-rate=90000,payload=96 \
             ! valve name=gate",
            true,
        ).map_err(|_| ERROR)?;
        branch.by_name("encoder").ok_or(ERROR)?.set_property(
            "target-bitrate",
            if motion { 6_000_000i32 } else { 4_000_000i32 },
        );
        let gate = branch.by_name("gate").ok_or(ERROR)?;
        let feed = branch.by_name("feed").ok_or(ERROR)?;
        let output = branch.static_pad("src").ok_or(ERROR)?;
        let frames = capture.by_name("frames").ok_or(ERROR)?;
        let input_gate = gate.clone();
        frames.connect("new-sample", false, move |args| {
            let sink = args[0].get::<gst::Element>().ok()?;
            let sample = sink.emit_by_name::<gst::Sample>("pull-sample", &[]);
            if !input_gate.property::<bool>("drop")
                && let Some(mut buffer) = sample.buffer_owned()
            {
                // The call clock predates this capture.
                buffer.make_mut().set_pts(None);
                buffer.make_mut().set_dts(None);
                if let Some(caps) = sample.caps_owned() {
                    let adjusted = gst::Sample::builder().buffer(&buffer).caps(&caps).build();
                    let _ = feed.emit_by_name::<gst::FlowReturn>("push-sample", &[&adjusted]);
                }
            }
            Some(gst::FlowReturn::Ok.to_value())
        });
        let pad = self.peer.request_pad_simple("sink_%u").ok_or(ERROR)?;
        let sender = ScreenSender {
            capture,
            _grant: grant,
            parent: self.capture.bin.clone(),
            branch,
            gate,
            peer: self.peer.clone(),
            pad,
            loss: Mutex::new(loss),
        };
        sender.pad.set_property("msid", "clarity-screen");
        sender
            .pad
            .property::<rtc::WebRTCRTPTransceiver>("transceiver")
            .set_property("direction", rtc::WebRTCRTPTransceiverDirection::Sendonly);
        sender.parent.add(&sender.branch).map_err(|_| ERROR)?;
        output.link(&sender.pad).map_err(|_| ERROR)?;
        sender.branch.sync_state_with_parent().map_err(|_| ERROR)?;
        sender
            .capture
            .set_state(gst::State::Playing)
            .map_err(|_| ERROR)?;
        let deadline = Instant::now() + Duration::from_secs(5);
        while sender.pad.current_caps().is_none() {
            if sender.lost() || Instant::now() >= deadline {
                return Err(ERROR.into());
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        Ok((sender, self.offer().await?))
    }

    pub async fn remove_screen(&self, screen: ScreenSender) -> Result<String, String> {
        drop(screen);
        self.offer().await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn screen_reoffers_retain_the_microphone_and_remove_capture() {
        let ice = IceConfiguration {
            ice_servers: vec![],
            expires_at: String::new(),
        };
        let (publisher, mut tx) = VoicePublisher::new(&ice, VoiceInput::TEST).unwrap();
        let (viewer, mut rx) =
            crate::VoiceReceiver::new(&ice, crate::VoiceOutput::Test { echo_cancel: false })
                .unwrap();
        let initial = publisher.offer().await.unwrap();
        publisher
            .answer(&viewer.answer(&initial).await.unwrap())
            .await
            .unwrap();
        tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                tokio::select! {
                    Some(event) = tx.recv() => match event {
                        VoiceTxEvent::Candidate { line, value } => viewer.candidate(line, &value),
                        VoiceTxEvent::Connected => break,
                        _ => panic!("unexpected publisher failure"),
                    },
                    Some(event) = rx.recv() => {
                        if let crate::VoiceRxEvent::Candidate { line, value } = event {
                            publisher.candidate(line, &value);
                        }
                    }
                }
            }
        })
        .await
        .unwrap();
        for motion in [false, true] {
            let source = SourceConfig::Synthetic(crate::SyntheticSource {
                width: 320,
                height: 180,
                frame_rate: 15,
            });
            let (screen, sdp) = publisher.start_screen(source, motion).await.unwrap();
            assert!(sdp.contains("msid:clarity-screen "));
            assert!(sdp.contains("msid:clarity-voice "));
            publisher
                .answer(&viewer.answer(&sdp).await.unwrap())
                .await
                .unwrap();
            screen.pause(true);
            assert!(screen.gate.property::<bool>("drop"));
            screen.pause(false);
            let pipeline = screen.capture.clone();
            let sdp = publisher.remove_screen(screen).await.unwrap();
            assert_eq!(pipeline.current_state(), gst::State::Null);
            assert!(sdp.contains("a=inactive"));
            publisher
                .answer(&viewer.answer(&sdp).await.unwrap())
                .await
                .unwrap();
        }
    }
}
