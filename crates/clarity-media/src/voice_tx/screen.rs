use super::*;
use crate::{
    CaptureStream, SourceConfig, VideoCodecId,
    broadcast::{build_source_head, wire_caps_notify},
};

/// Auto prefers a working hardware AV1 encoder. VP8 is available for
/// calls with viewers that cannot decode AV1.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ScreenEncoding {
    #[default]
    Auto,
    Vp8,
}

/// Probe on the blocking pool before the final app identity check. The
/// first offer includes all usable payloads, even when starting on VP8.
impl ScreenEncoding {
    pub async fn prepare(self, motion: bool) -> Result<ScreenEncoder, String> {
        tokio::task::spawn_blocking(move || {
            let available = crate::broadcast::group_av1_available();
            let hardware = if available && self == Self::Auto {
                crate::broadcast::group_av1(if motion { 6000 } else { 4000 })
            } else {
                None
            };
            ScreenEncoder { motion, hardware }
        })
        .await
        .map_err(|_| ERROR.into())
    }
}

pub struct ScreenEncoder {
    motion: bool,
    hardware: Option<Vec<gst::Element>>,
}

const ERROR: &str = "Screen capture unavailable";

/// Each capture has its own bus. Losing the window or application audio
/// ends the share together and keeps the microphone pipeline running.
/// Pause closes both the input and RTP gates. Drop retires both branches
/// before releasing the capture grant, including on a cancelled offer.
pub struct ScreenSender {
    publisher: Arc<Capture>,
    codec: VideoCodecId,
    video: Track,
    sound: Option<Track>,
    _grant: Option<CaptureStream>,
    loss: Mutex<mpsc::UnboundedReceiver<crate::BroadcastEvent>>,
}

pub(super) struct Branch {
    bin: gst::Bin,
    gate: gst::Element,
    faults: mpsc::UnboundedSender<()>,
}

impl Branch {
    pub(super) fn close(&self) {
        self.gate.set_property("drop", true);
    }

    pub(super) fn report(&self, source: &gst::Object) -> bool {
        if source == self.bin.upcast_ref::<gst::Object>() || source.has_as_ancestor(&self.bin) {
            let _ = self.faults.send(());
            return true;
        }
        false
    }
}

struct Track {
    samples: Option<gst::glib::SignalHandlerId>,
    block: Option<gst::PadProbeId>,
    first: mpsc::Receiver<()>,
    capture: gst::Pipeline,
    parent: gst::Bin,
    branch: Arc<Branch>,
    faults: Mutex<mpsc::UnboundedReceiver<()>>,
    pad: gst::Pad,
}

impl ScreenSender {
    /// Release the first RTP packets only once the SFU accepts this share.
    pub fn begin(&mut self) {
        // The first packet is already downstream of the valve. Keep it
        // blocked until unlink if the publisher retired during negotiation.
        let gate = self.publisher.gate.lock().expect("microphone gate");
        if *gate == CaptureGate::Failed {
            return;
        }
        self.video.begin();
        if let Some(sound) = &mut self.sound {
            sound.begin();
        }
    }

    pub fn codec(&self) -> VideoCodecId {
        self.codec
    }

    pub fn pause(&self, paused: bool) {
        let gate = self.publisher.gate.lock().expect("microphone gate");
        let paused = paused || *gate == CaptureGate::Failed;
        if let Some(sound) = &self.sound {
            sound.branch.gate.set_property("drop", paused);
        }
        self.video.branch.gate.set_property("drop", paused);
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
    fn begin(&mut self) {
        if let Some(id) = self.block.take() {
            self.branch.bin.static_pad("src").unwrap().remove_probe(id);
        }
    }

    fn push_silence(&self) -> Result<(), String> {
        // 100 ms of 48 kHz stereo S16LE, as attach_sound delivers it.
        let buffer = gst::Buffer::from_slice([0u8; 48_000 * 2 * 2 / 10]);
        let caps = gst::Caps::builder("audio/x-raw")
            .field("format", "S16LE")
            .field("rate", 48_000)
            .field("channels", 2)
            .field("layout", "interleaved")
            .field("channel-mask", gst::Bitmask::new(3))
            .build();
        let sample = gst::Sample::builder().buffer(&buffer).caps(&caps).build();
        self.branch
            .bin
            .by_name("feed")
            .ok_or(ERROR)?
            .emit_by_name::<gst::FlowReturn>("push-sample", &[&sample])
            .into_result()
            .map(drop)
            .map_err(|_| ERROR.into())
    }

    fn lost(&self) -> bool {
        self.faults
            .lock()
            .expect("screen faults")
            .try_recv()
            .is_ok()
            || self.capture.bus().is_some_and(|bus| {
                bus.pop_filtered(&[gst::MessageType::Error, gst::MessageType::Eos])
                    .is_some()
            })
    }
}

impl Drop for Track {
    fn drop(&mut self) {
        self.branch.close();
        if let Some(id) = self.samples.take() {
            self.capture
                .by_name("frames")
                .expect("capture sink")
                .disconnect(id);
        }
        // Pion stops an inactive transceiver. Keep it available for the
        // next publication without advertising a sender. This publisher
        // has no subscriptions, so the SFU has nothing to send back.
        self.pad
            .property::<rtc::WebRTCRTPTransceiver>("transceiver")
            .set_property("direction", rtc::WebRTCRTPTransceiverDirection::Recvonly);
        if let Some(src) = self.pad.peer() {
            let _ = src.unlink(&self.pad);
        }

        // Unlink before releasing a cancelled share's first packet.
        self.begin();
        let _ = self.branch.bin.set_state(gst::State::Null);
        let _ = self.parent.remove(&self.branch.bin);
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
        audio: Option<String>,
        encoder: ScreenEncoder,
    ) -> Result<(ScreenSender, String), String> {
        if *self.capture.gate.lock().expect("microphone gate") == CaptureGate::Failed
            || matches!(source, SourceConfig::Idle)
            || self
                .peer
                .property::<rtc::WebRTCPeerConnectionState>("connection-state")
                != rtc::WebRTCPeerConnectionState::Connected
        {
            return Err("Screen requires connected publisher".into());
        }
        let ScreenEncoder { motion, hardware } = encoder;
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
        let kbps = if motion { 6000 } else { 4000 };
        wire_caps_notify(
            &head,
            &capture.by_name("normalize").ok_or(ERROR)?,
            if hardware.is_some() { "NV12" } else { "I420" },
            (1920, 1080),
            fps,
        )
        .map_err(|_| ERROR)?;
        // A probe cannot reserve a hardware session. If the driver
        // refuses this encoder, retire it before announcing any track.
        // Retry the same selected source with software, never a new grant.
        let accelerated = if let Some(chain) = hardware {
            self.try_hardware(capture.clone(), chain).await.ok()
        } else {
            None
        };
        let (codec, video) = if let Some(track) = accelerated {
            (VideoCodecId::Av1, track)
        } else {
            let branch = gst::parse::bin_from_description(
                "appsrc name=feed is-live=true format=time do-timestamp=true max-buffers=2 leaky-type=downstream \
                 ! videoconvert ! vp8enc name=encoder deadline=1 cpu-used=8 threads=4 end-usage=cbr keyframe-max-dist=60 \
                 ! rtpvp8pay pt=96 picture-id-mode=15-bit \
                 ! application/x-rtp,media=video,encoding-name=VP8,clock-rate=90000,payload=96 \
                 ! valve name=gate",
                true,
            ).map_err(|_| ERROR)?;
            branch
                .by_name("encoder")
                .ok_or(ERROR)?
                .set_property("target-bitrate", kbps * 1000);
            (
                VideoCodecId::Vp8,
                self.attach(capture, branch, "clarity-screen")
                    .map_err(|_| "VP8 attach failed")?,
            )
        };
        let sound = input.map(|input| self.attach_sound(input)).transpose()?;
        let mut sender = ScreenSender {
            publisher: self.capture.clone(),
            codec,
            video,
            sound,
            _grant: grant,
            loss: Mutex::new(loss),
        };
        if codec == VideoCodecId::Vp8 {
            Self::await_rtp(&mut sender.video).await?;
        }
        if let Some(sound) = &mut sender.sound {
            Self::await_sound(sound).await?;
        }
        if sender.lost() {
            return Err("Screen input lost during startup".into());
        }
        Ok((sender, self.offer().await?))
    }

    async fn await_rtp(track: &mut Track) -> Result<(), String> {
        let deadline = Instant::now() + Duration::from_secs(5);
        while track.pad.current_caps().is_none() || track.first.try_recv().is_err() {
            if track.lost() {
                return Err("RTP startup failed".into());
            }
            if Instant::now() >= deadline {
                return Err("RTP startup timed out".into());
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        Ok(())
    }

    /// A paused application can deliver nothing until it resumes. Silence
    /// starts the encoder then, so the share begins and carries later sound.
    async fn await_sound(track: &mut Track) -> Result<(), String> {
        match tokio::time::timeout(Duration::from_secs(1), Self::await_rtp(track)).await {
            Ok(result) => result,
            Err(_) => {
                track.push_silence()?;
                Self::await_rtp(track).await
            }
        }
    }

    async fn try_hardware(
        &self,
        capture: gst::Pipeline,
        chain: Vec<gst::Element>,
    ) -> Result<Track, String> {
        let bin = gst::Bin::new();
        let feed = gst::parse::launch("appsrc name=feed is-live=true format=time do-timestamp=true max-buffers=2 leaky-type=downstream").map_err(|_| ERROR)?;
        let gate = gst::ElementFactory::make("valve")
            .name("gate")
            .build()
            .map_err(|_| ERROR)?;
        let elements: Vec<_> = std::iter::once(feed)
            .chain(chain)
            .chain([gate.clone()])
            .collect();
        bin.add_many(&elements).map_err(|_| ERROR)?;
        gst::Element::link_many(&elements).map_err(|_| ERROR)?;
        let src = gst::GhostPad::builder_with_target(&gate.static_pad("src").ok_or(ERROR)?)
            .map_err(|_| ERROR)?
            .name("src")
            .build();
        bin.add_pad(&src).map_err(|_| ERROR)?;
        let mut track = self.attach(capture, bin, "clarity-av1")?;
        Self::await_rtp(&mut track).await?;
        Ok(track)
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
        let (faults, rx) = mpsc::unbounded_channel();
        let branch = Arc::new(Branch {
            bin: branch,
            gate,
            faults,
        });
        {
            let state = self.capture.gate.lock().expect("microphone gate");
            if *state == CaptureGate::Failed {
                return Err(ERROR.into());
            }
            let mut screens = self.capture.screens.lock().expect("screen branches");
            screens.retain(|entry| entry.strong_count() > 0);
            screens.push(Arc::downgrade(&branch));
        }
        let samples = frames.connect("new-sample", false, move |args| {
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
        // LiveKit retains the first negotiated codec for a reused MID.
        // Keep one pad per video codec and one for application audio.
        let pad = self
            .peer
            .sink_pads()
            .into_iter()
            .find(|pad| pad.property::<Option<String>>("msid").as_deref() == Some(msid))
            .or_else(|| self.peer.request_pad_simple("sink_%u"))
            .filter(|p| !p.is_linked())
            .ok_or(ERROR)?;
        let (first, ready) = mpsc::channel(1);
        // An encoder error can send EOS before the software retry.
        // Never end the reusable input for this source-specific failure.
        output
            .add_probe(gst::PadProbeType::EVENT_DOWNSTREAM, |_, info| {
                if info
                    .event()
                    .is_some_and(|e| e.type_() == gst::EventType::Eos)
                {
                    // Consume EOS here. On 1.22 returning Drop makes the
                    // event path try to unref the already consumed event.
                    gst::PadProbeReturn::Handled
                } else {
                    gst::PadProbeReturn::Ok
                }
            })
            .ok_or(ERROR)?;
        // On a reused pad webrtcbin can forward the new SSRC immediately.
        // Keep caps flowing for SDP but hold media until the remote answer.
        let block = output
            .add_probe(
                gst::PadProbeType::BLOCK
                    | gst::PadProbeType::BUFFER
                    | gst::PadProbeType::BUFFER_LIST,
                move |_, _| {
                    let _ = first.try_send(());
                    gst::PadProbeReturn::Ok
                },
            )
            .ok_or(ERROR)?;
        let sender = Track {
            samples: Some(samples),
            block: Some(block),
            first: ready,
            faults: Mutex::new(rx),
            capture,
            parent: self.capture.bin.clone(),
            branch,
            pad,
        };
        sender.pad.set_property("msid", msid);
        sender
            .pad
            .property::<rtc::WebRTCRTPTransceiver>("transceiver")
            .set_property("direction", rtc::WebRTCRTPTransceiverDirection::Sendonly);
        sender.parent.add(&sender.branch.bin).map_err(|_| ERROR)?;
        output.link(&sender.pad).map_err(|_| ERROR)?;
        sender
            .branch
            .bin
            .sync_state_with_parent()
            .map_err(|_| "Screen encoder activation failed")?;
        sender
            .capture
            .set_state(gst::State::Playing)
            .map_err(|_| "Screen input activation failed")?;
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
    async fn retirement_stops_active_and_pending_shares_before_worker_cleanup() {
        for active in [true, false] {
            let (publisher, viewer) = connected_pair().await;
            let source = || {
                SourceConfig::Synthetic(crate::SyntheticSource {
                    width: 320,
                    height: 180,
                    frame_rate: 15,
                })
            };
            let encoder = ScreenEncoding::Vp8.prepare(false).await.unwrap();
            let (mut screen, offer) = publisher
                .start_screen(source(), Some("test-tone".into()), encoder)
                .await
                .unwrap();
            if active {
                publisher
                    .answer(&viewer.answer(&offer).await.unwrap())
                    .await
                    .unwrap();
                screen.begin();
            }
            let check = |screen: &ScreenSender, closed| {
                for track in [&screen.video, screen.sound.as_ref().unwrap()] {
                    assert_eq!(track.branch.gate.property::<bool>("drop"), closed);
                    assert_eq!(track.block.is_none(), active);
                }
            };
            publisher.silence();
            check(&screen, false);
            publisher.retire();
            check(&screen, true);
            screen.pause(false);
            screen.begin();
            check(&screen, true);
            drop(screen);
            let encoder = ScreenEncoding::Vp8.prepare(false).await.unwrap();
            assert!(
                publisher
                    .start_screen(source(), None, encoder)
                    .await
                    .is_err()
            );
        }
    }

    #[tokio::test]
    async fn a_paused_application_starts_silent_and_is_heard_when_it_resumes() {
        let (publisher, viewer) = connected_pair().await;
        let input = gst::ElementFactory::make("appsrc")
            .property("is-live", true)
            .property_from_str("format", "time")
            .property("do-timestamp", true)
            .build()
            .unwrap();
        let mut track = publisher.attach_sound(input.clone()).unwrap();
        VoicePublisher::await_sound(&mut track).await.unwrap();
        let offer = publisher.offer().await.unwrap();
        assert!(offer.contains("msid:clarity-sound "));
        publisher
            .answer(&viewer.answer(&offer).await.unwrap())
            .await
            .unwrap();
        let sent = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let seen = sent.clone();
        track
            .branch
            .bin
            .static_pad("src")
            .unwrap()
            .add_probe(gst::PadProbeType::BUFFER, move |_, _| {
                seen.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                gst::PadProbeReturn::Ok
            })
            .unwrap();
        track.begin();
        // The silence is worth a few packets. Only resumed sound adds more.
        let caps = gst::Caps::builder("audio/x-raw")
            .field("format", "S16LE")
            .field("rate", 44_100)
            .field("channels", 1)
            .field("layout", "interleaved")
            .build();
        tokio::time::timeout(Duration::from_secs(10), async {
            while sent.load(std::sync::atomic::Ordering::Relaxed) < 20 {
                let buffer = gst::Buffer::from_slice([9u8; 44_100 * 2 / 50]);
                let sample = gst::Sample::builder().buffer(&buffer).caps(&caps).build();
                let _ = input.emit_by_name::<gst::FlowReturn>("push-sample", &[&sample]);
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .expect("resumed sound must reach the call");
        assert!(!track.lost());
    }

    async fn connected_pair() -> (VoicePublisher, crate::VoiceReceiver) {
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
        (publisher, viewer)
    }

    #[tokio::test]
    async fn screen_reoffers_bound_media_lines_and_retain_the_microphone() {
        let (publisher, viewer) = connected_pair().await;
        let mut ids = std::collections::HashSet::new();
        for (round, (motion, simulate_busy)) in
            [(false, false), (false, false), (true, false), (false, true)]
                .into_iter()
                .cycle()
                .take(12)
                .enumerate()
        {
            let source = SourceConfig::Synthetic(crate::SyntheticSource {
                width: 320,
                height: 180,
                frame_rate: 15,
            });
            let preference = if motion {
                ScreenEncoding::Auto
            } else {
                ScreenEncoding::Vp8
            };
            let mut encoder = preference.prepare(motion).await.unwrap();
            if simulate_busy {
                let failed = gst::parse::bin_from_description(
                    "identity error-after=1 ! videoconvert ! vp8enc deadline=1 ! rtpvp8pay",
                    true,
                )
                .unwrap();
                encoder.hardware = Some(vec![failed.upcast()]);
            }
            let (mut screen, sdp) = publisher
                .start_screen(source, motion.then(|| "test-tone".into()), encoder)
                .await
                .unwrap();
            if !motion {
                assert_eq!(screen.codec(), VideoCodecId::Vp8);
            }
            assert!((1..=2).contains(&sdp.matches("m=video ").count()));
            assert!(!sdp.contains("H264"));
            if crate::broadcast::group_av1_available() {
                assert!(sdp.contains("a=rtpmap:102 AV1/90000"));
                let first = sdp.lines().find(|l| l.starts_with("m=video ")).unwrap();
                assert!(
                    first.ends_with(" 96 102"),
                    "first payload map must survive switching"
                );
            } else {
                assert_eq!(screen.codec(), VideoCodecId::Vp8);
            }
            let cid = sdp
                .lines()
                .find_map(|l| l.split_once("msid:clarity-screen "))
                .unwrap()
                .1;
            assert!(
                ids.insert(cid.to_owned()),
                "a late acknowledgement must never match the next share"
            );
            assert_eq!(
                sdp.matches("m=audio ").count(),
                if round < 2 { 1 } else { 2 }
            );
            assert!(sdp.contains("msid:clarity-voice "));
            assert_eq!(sdp.contains("msid:clarity-sound "), motion);
            assert_eq!(
                sdp.matches("rtpmap:111 OPUS/48000/2").count(),
                if round >= 2 { 2 } else { 1 }
            );
            // Supply LiveKit's subscriber-side identity while retaining
            // the negotiated media, payload types and actual SSRCs.
            let sink = crate::FrameSink::default();
            let id = format!("TR_screen{round}");
            viewer.set_screens(vec![("peer".into(), id.clone(), sink.clone())]);
            let routed = sdp.replace("msid:clarity-screen ", &format!("msid:peer|{id} "));
            let answer = viewer.answer(&routed).await.unwrap();
            publisher.answer(&answer).await.unwrap();
            // Cancel one accepted offer before releasing even its first frame.
            if round == 6 {
                let sdp = publisher.remove_screen(screen).await.unwrap();
                publisher
                    .answer(&viewer.answer(&sdp).await.unwrap())
                    .await
                    .unwrap();
                assert!(sink.lock().unwrap().is_none());
                continue;
            }
            screen.begin();
            tokio::time::timeout(Duration::from_secs(8), async {
                while sink.lock().unwrap().is_none() {
                    tokio::time::sleep(Duration::from_millis(25)).await;
                }
            })
            .await
            .unwrap_or_else(|_| panic!("missing {:?} frame round {round}", screen.codec()));
            let frame = sink.lock().unwrap().take().unwrap();
            assert_eq!((frame.width, frame.height), (320, 180));
            screen.pause(true);
            assert!(screen.video.branch.gate.property::<bool>("drop"));
            if let Some(sound) = &screen.sound {
                assert!(sound.branch.gate.property::<bool>("drop"));
            }
            screen.pause(false);
            let pipeline = screen.video.capture.clone();
            let audio = screen.sound.as_ref().map(|track| track.capture.clone());
            if let Some(audio) = &audio {
                audio.bus().unwrap().post(gst::message::Eos::new()).unwrap();
                assert!(screen.lost());
            }
            let encoder = screen.video.branch.bin.by_name("feed").unwrap();
            gst::element_error!(encoder, gst::StreamError::Encode, ("test screen failure"));
            assert!(screen.lost());
            assert!(publisher.open_gain(), "screen failure must preserve voice");
            let sdp = publisher.remove_screen(screen).await.unwrap();
            assert_eq!(pipeline.current_state(), gst::State::Null);
            if let Some(audio) = audio {
                assert_eq!(audio.current_state(), gst::State::Null);
            }
            assert!(sdp.contains("a=recvonly"));
            assert!(!sdp.contains("msid:clarity-screen "));
            assert!(!sdp.contains("msid:clarity-sound "));
            publisher
                .answer(&viewer.answer(&sdp).await.unwrap())
                .await
                .unwrap();
        }
    }
}
