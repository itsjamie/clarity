use super::*;
use crate::{
    CaptureStream, SourceConfig,
    broadcast::{build_source_head, wire_caps_notify},
};

const ERROR: &str = "Screen capture unavailable";

/// Each capture has its own bus. Losing the window or application audio
/// ends the share together and keeps the microphone pipeline running.
/// Pause closes both the input and RTP gates. Drop retires both branches
/// before releasing the capture grant, including on a cancelled offer.
pub struct ScreenSender {
    video: Track,
    sound: Option<Track>,
    _grant: Option<CaptureStream>,
    loss: Mutex<mpsc::UnboundedReceiver<crate::BroadcastEvent>>,
}

struct Track {
    capture: gst::Pipeline,
    parent: gst::Bin,
    branch: gst::Bin,
    gate: gst::Element,
    peer: gst::Element,
    pad: gst::Pad,
}

impl ScreenSender {
    pub fn pause(&self, paused: bool) {
        if let Some(sound) = &self.sound {
            sound.gate.set_property("drop", paused);
        }
        self.video.gate.set_property("drop", paused);
    }

    pub fn lost(&self) -> bool {
        self.loss.lock().expect("screen events").try_recv().is_ok()
            || self.video.lost()
            || self.sound.as_ref().is_some_and(Track::lost)
    }
}

impl Drop for ScreenSender {
    fn drop(&mut self) {
        // Close audio before video teardown can wait for a device.
        self.pause(true);
    }
}

impl Track {
    fn lost(&self) -> bool {
        self.capture.bus().is_some_and(|bus| {
            bus.pop_filtered(&[gst::MessageType::Error, gst::MessageType::Eos])
                .is_some()
        })
    }
}

impl Drop for Track {
    fn drop(&mut self) {
        self.gate.set_property("drop", true);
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

// The caller must verify the selected application still owns this target
// and cannot capture Clarity. Never retry with a default audio source.
fn sound_source(synthetic: bool, target: &str) -> Result<gst::Element, String> {
    if synthetic {
        if target != "test-tone" {
            return Err(ERROR.into());
        }
        return gst::ElementFactory::make("audiotestsrc")
            .property("is-live", true)
            .property("freq", 880.0f64)
            .property("volume", 0.4f64)
            .build()
            .map_err(|_| ERROR.into());
    }
    let serial = target.parse::<u64>().map_err(|_| ERROR)?;
    if serial == 0 || serial.to_string() != target {
        return Err(ERROR.into());
    }
    #[cfg(windows)]
    if !crate::supports_process_loopback() || serial == u64::from(std::process::id()) {
        return Err(ERROR.into());
    }
    let source = crate::broadcast::application_source(target).map_err(|_| ERROR)?;
    #[cfg(not(windows))]
    {
        if source.find_property("stream-properties").is_none() {
            return Err(ERROR.into());
        }
        let properties = gst::Structure::builder("props")
            .field("node.dont-reconnect", "true")
            .field("node.dont-fallback", "true")
            .build();
        source.set_property("stream-properties", properties);
    }
    Ok(source)
}

impl VoicePublisher {
    /// Optional audio is a single verified process ID or PipeWire stream
    /// serial. Synthetic screens accept only the explicit test tone.
    pub async fn start_screen(
        &self,
        source: SourceConfig,
        motion: bool,
        audio: Option<String>,
    ) -> Result<(ScreenSender, String), String> {
        if matches!(source, SourceConfig::Idle)
            || self
                .peer
                .property::<rtc::WebRTCPeerConnectionState>("connection-state")
                != rtc::WebRTCPeerConnectionState::Connected
        {
            return Err(ERROR.into());
        }
        let input = audio
            .as_deref()
            .map(|target| sound_source(matches!(source, SourceConfig::Synthetic(_)), target))
            .transpose()?;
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
        let video = self.attach(capture, branch, "clarity-screen")?;
        let sound = input.map(|input| self.attach_sound(input)).transpose()?;
        let sender = ScreenSender {
            video,
            sound,
            _grant: grant,
            loss: Mutex::new(loss),
        };
        let deadline = Instant::now() + Duration::from_secs(5);
        while sender.video.pad.current_caps().is_none()
            || sender
                .sound
                .as_ref()
                .is_some_and(|t| t.pad.current_caps().is_none())
        {
            if sender.lost() || Instant::now() >= deadline {
                return Err(ERROR.into());
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        Ok((sender, self.offer().await?))
    }

    fn attach_sound(&self, input: gst::Element) -> Result<Track, String> {
        let capture = gst::parse::launch(
            "audioconvert name=convert ! audioresample ! audio/x-raw,format=S16LE,rate=48000,channels=2 \
             ! appsink name=frames sync=false max-buffers=4 drop=true emit-signals=true",
        ).map_err(|_| ERROR)?.downcast::<gst::Pipeline>().map_err(|_| ERROR)?;
        capture.add(&input).map_err(|_| ERROR)?;
        input
            .link(&capture.by_name("convert").ok_or(ERROR)?)
            .map_err(|_| ERROR)?;
        // Match the bundled microphone's Opus mapping. A distinct PT
        // negotiated locally but yielded silent playback through LiveKit.
        let branch = gst::parse::bin_from_description(
            "appsrc name=feed is-live=true format=time do-timestamp=true max-buffers=4 leaky-type=downstream \
             ! opusenc bitrate=96000 audio-type=generic inband-fec=true packet-loss-percentage=5 \
             ! rtpopuspay pt=111 ! application/x-rtp,media=audio,encoding-name=OPUS,clock-rate=48000,encoding-params=(string)2,payload=111 \
             ! valve name=gate",true).map_err(|_| ERROR)?;
        self.attach(capture, branch, "clarity-sound")
    }

    fn attach(
        &self,
        capture: gst::Pipeline,
        branch: gst::Bin,
        msid: &str,
    ) -> Result<Track, String> {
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
        let sender = Track {
            capture,
            parent: self.capture.bin.clone(),
            branch,
            gate,
            peer: self.peer.clone(),
            pad,
        };
        sender.pad.set_property("msid", msid);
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
        Ok(sender)
    }

    pub async fn remove_screen(&self, screen: ScreenSender) -> Result<String, String> {
        drop(screen);
        self.offer().await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_missing_application_never_falls_back_to_the_default_device() {
        for target in ["", "0", "0001", "@DEFAULT_MONITOR@", "test-tone"] {
            assert!(sound_source(false, target).is_err());
        }
        assert!(sound_source(true, "1").is_err());
        #[cfg(windows)]
        assert!(sound_source(false, &std::process::id().to_string()).is_err());
    }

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
            let (screen, sdp) = publisher
                .start_screen(source, motion, motion.then(|| "test-tone".into()))
                .await
                .unwrap();
            assert!(sdp.contains("msid:clarity-screen "));
            assert!(sdp.contains("msid:clarity-voice "));
            assert_eq!(sdp.contains("msid:clarity-sound "), motion);
            assert_eq!(
                sdp.matches("rtpmap:111 OPUS/48000/2").count(),
                if motion { 2 } else { 1 }
            );
            publisher
                .answer(&viewer.answer(&sdp).await.unwrap())
                .await
                .unwrap();
            screen.pause(true);
            assert!(screen.video.gate.property::<bool>("drop"));
            if let Some(sound) = &screen.sound {
                assert!(sound.gate.property::<bool>("drop"));
            }
            screen.pause(false);
            let pipeline = screen.video.capture.clone();
            let audio = screen.sound.as_ref().map(|track| track.capture.clone());
            if let Some(audio) = &audio {
                audio.bus().unwrap().post(gst::message::Eos::new()).unwrap();
                assert!(screen.lost());
            }
            let sdp = publisher.remove_screen(screen).await.unwrap();
            assert_eq!(pipeline.current_state(), gst::State::Null);
            if let Some(audio) = audio {
                assert_eq!(audio.current_state(), gst::State::Null);
            }
            assert!(sdp.contains("a=inactive"));
            publisher
                .answer(&viewer.answer(&sdp).await.unwrap())
                .await
                .unwrap();
        }
    }
}
