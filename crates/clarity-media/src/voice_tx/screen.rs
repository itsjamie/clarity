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

/// Frames per second and kbit/s.
fn rates(motion: bool) -> (i32, u32) {
    if motion { (60, 6000) } else { (30, 4000) }
}

/// Each capture has its own bus. Losing the window or application audio
/// ends the share together and keeps the microphone pipeline running.
/// Pause closes both the input and RTP gates. Another source can take over
/// the tracks, see [`VoicePublisher::change_screen`]. Drop retires both branches
/// before releasing the capture grant, including on a cancelled offer.
pub struct ScreenSender {
    publisher: Arc<Capture>,
    codec: VideoCodecId,
    video: Track,
    sound: Option<Track>,
    _grant: Option<CaptureStream>,
    loss: Mutex<mpsc::UnboundedReceiver<crate::BroadcastEvent>>,
}

/// What a running share sends. Its next source has to fit that.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ScreenTracks {
    codec: VideoCodecId,
    sound: bool,
}

/// The next source of a running share, open and delivering. Dropping it
/// leaves that share as it was.
pub struct ScreenSource {
    video: Input,
    kbps: u32,
    sound: NextSound,
    grant: Option<CaptureStream>,
    loss: mpsc::UnboundedReceiver<crate::BroadcastEvent>,
}

enum NextSound {
    None,
    /// For the sound track that the share has already.
    Input(Input),
    /// The first sound of the share. Its track still has to be offered.
    Track(Track),
}

/// What a change of source did to the sound of a share.
#[derive(Clone, Debug, PartialEq, Eq)]
#[must_use]
pub enum SoundChange {
    /// There is no sound track, as before.
    None,
    /// The sound track there was carries the new sound.
    Heard,
    /// The sound track there was has nothing to send.
    Silent,
    /// A new track carries it from [`ScreenSender::begin`] on. This is its
    /// offer.
    Added(String),
}

/// What the encoder of a screen gets, in kbit/s.
pub(super) struct Rate {
    codec: VideoCodecId,
    encoder: gst::glib::WeakRef<gst::Element>,
    /// With what is sent again.
    whole: u32,
    now: u32,
}

impl Capture {
    fn rate_screen(&self, codec: VideoCodecId, encoder: &gst::Element, kbps: u32) {
        *self.screen_rate.lock().expect("screen rate") = Some(Rate {
            codec,
            encoder: encoder.downgrade(),
            whole: kbps,
            now: 0,
        });
        self.make_room();
    }

    pub(super) fn make_room(&self) {
        let mut rate = self.screen_rate.lock().expect("screen rate");
        let Some(rate) = rate.as_mut() else {
            return;
        };
        // Nothing measures what this connection carries. Losses are the only
        // sign of too much, so the picture gives way by more than them.
        let kbps = rate.whole - 2 * self.again.part_of(rate.whole);
        if kbps != rate.now
            && let Some(encoder) = rate.encoder.upgrade()
        {
            crate::broadcast::set_group_rate(rate.codec, &encoder, kbps);
            rate.now = kbps;
        }
    }
}

pub(super) struct Branch {
    bin: gst::Bin,
    gate: gst::Element,
    feed: gst::Element,
    faults: mpsc::UnboundedSender<()>,
}

impl Branch {
    pub(super) fn close(&self) {
        self.gate.set_property("drop", true);
    }

    /// Encode this next. A closed gate drops it.
    fn push(&self, sample: &gst::Sample) -> Result<(), gst::FlowError> {
        if self.gate.property::<bool>("drop") {
            return Ok(());
        }
        let (Some(mut buffer), Some(caps)) = (sample.buffer_owned(), sample.caps_owned()) else {
            return Ok(());
        };
        // The call clock predates every capture.
        buffer.make_mut().set_pts(None);
        buffer.make_mut().set_dts(None);
        let sample = gst::Sample::builder().buffer(&buffer).caps(&caps).build();
        self.feed
            .emit_by_name::<gst::FlowReturn>("push-sample", &[&sample])
            .into_result()
            .map(drop)
    }

    pub(super) fn report(&self, source: &gst::Object) -> bool {
        if source == self.bin.upcast_ref::<gst::Object>() || source.has_as_ancestor(&self.bin) {
            let _ = self.faults.send(());
            return true;
        }
        false
    }
}

/// One capture with its own clock and bus. It holds only its newest media
/// until it feeds a branch. Dropping it stops the capture, so nothing of it
/// can follow the media of whatever feeds that branch next.
struct Input {
    capture: gst::Pipeline,
    frames: gst::Element,
    /// What it delivered before it had a branch to feed.
    early: Option<gst::Sample>,
    samples: Option<gst::glib::SignalHandlerId>,
}

impl Input {
    fn new(capture: gst::Pipeline) -> Result<Self, String> {
        Ok(Self {
            frames: capture.by_name("frames").ok_or(ERROR)?,
            capture,
            early: None,
            samples: None,
        })
    }

    /// Start it beside the call, because a device can take its time to open.
    /// It goes along, so one that nobody waits for any more stops when it is
    /// open.
    async fn started(self) -> Result<Self, String> {
        let start = move || self.capture.set_state(gst::State::Playing).map(|_| self);
        match tokio::task::spawn_blocking(start).await {
            Ok(Ok(started)) => Ok(started),
            _ => Err("Screen input activation failed".into()),
        }
    }

    fn newest(&self) -> Option<gst::Sample> {
        let next = || {
            self.frames
                .emit_by_name::<Option<gst::Sample>>("try-pull-sample", &[&0u64])
        };
        std::iter::from_fn(next).last()
    }

    /// Wait for the first media of a started capture.
    async fn delivers(&mut self) -> Result<(), String> {
        let deadline = Instant::now() + Duration::from_secs(5);
        while self.early.is_none() {
            if self.lost() {
                return Err("Screen input lost during startup".into());
            }
            if Instant::now() >= deadline {
                return Err("Screen input timed out".into());
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
            self.early = self.newest();
        }
        Ok(())
    }

    /// Send what comes from now on, starting with the newest there is.
    fn feed(&mut self, branch: Arc<Branch>) {
        if let Some(sample) = self.newest().or(self.early.take()) {
            let _ = branch.push(&sample);
        }
        let samples = self.frames.connect("new-sample", false, move |args| {
            let sink = args[0].get::<gst::Element>().ok()?;
            let _ = branch.push(&sink.emit_by_name::<gst::Sample>("pull-sample", &[]));
            Some(gst::FlowReturn::Ok.to_value())
        });
        self.samples = Some(samples);
    }

    fn detach(&mut self) {
        if let Some(id) = self.samples.take() {
            self.frames.disconnect(id);
        }
    }

    fn lost(&self) -> bool {
        self.capture.bus().is_some_and(|bus| {
            bus.pop_filtered(&[gst::MessageType::Error, gst::MessageType::Eos])
                .is_some()
        })
    }
}

impl Drop for Input {
    fn drop(&mut self) {
        self.detach();
        let _ = self.capture.set_state(gst::State::Null);
    }
}

struct Track {
    /// None after a change to a source without this kind of media.
    input: Option<Input>,
    block: Option<gst::PadProbeId>,
    first: mpsc::Receiver<()>,
    parent: gst::Bin,
    branch: Arc<Branch>,
    faults: Mutex<mpsc::UnboundedReceiver<()>>,
    pad: gst::Pad,
}

impl ScreenSender {
    /// Release the first RTP packets only once the SFU accepts this share.
    pub fn begin(&mut self) {
        // The first packet is held before the valve. If the caller
        // paused an unwatched share, the valve discards it too.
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

    pub fn tracks(&self) -> ScreenTracks {
        ScreenTracks {
            codec: self.codec,
            sound: self.sound.is_some(),
        }
    }

    /// Send this source instead. None when its sound came with a new track,
    /// which still has to be offered.
    fn change(&mut self, next: ScreenSource, watched: bool) -> Option<SoundChange> {
        if let Some(encoder) = self.video.branch.bin.by_name("encoder") {
            self.publisher.rate_screen(self.codec, &encoder, next.kbps);
        }
        self.video.carry(Some(next.video));
        let change = match (&mut self.sound, next.sound) {
            (None, NextSound::Track(track)) => {
                self.sound = Some(track);
                None
            }
            (Some(track), NextSound::Input(input)) => {
                track.carry(Some(input));
                Some(SoundChange::Heard)
            }
            (Some(track), _) => {
                track.carry(None);
                Some(SoundChange::Silent)
            }
            (None, _) => Some(SoundChange::None),
        };
        // The grant of a source outlives its capture.
        self._grant = next.grant;
        self.loss = Mutex::new(next.loss);
        self.pause(!watched);
        change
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
            self.branch
                .gate
                .static_pad("sink")
                .unwrap()
                .remove_probe(id);
        }
    }

    /// Send the media of another capture, or none. The one before it stops
    /// first, or media of both could reach the encoder in turns.
    fn carry(&mut self, next: Option<Input>) {
        self.input = None;
        self.input = next.map(|mut input| {
            input.feed(self.branch.clone());
            input
        });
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
        self.branch.push(&sample).map_err(|_| ERROR.into())
    }

    fn lost(&self) -> bool {
        self.faults
            .lock()
            .expect("screen faults")
            .try_recv()
            .is_ok()
            || self.input.as_ref().is_some_and(Input::lost)
    }
}

impl Drop for Track {
    fn drop(&mut self) {
        self.branch.close();
        if let Some(input) = &mut self.input {
            input.detach();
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
        // The capture stops last, together with its field.
    }
}

// The caller must verify the selected application still owns this target
// and cannot capture Clarity. Never retry with a default audio source.
pub(crate) fn sound_source(synthetic: bool, target: &str) -> Result<gst::Element, String> {
    if synthetic {
        if target != "test-tone" {
            return Err(ERROR.into());
        }
        // Left only, so tests notice when somebody hears it in mono.
        return gst::parse::bin_from_description(
            "audiotestsrc is-live=true freq=880 volume=0.4 ! audio/x-raw,channels=1 \
             ! audioconvert mix-matrix=\"<<(float)1.0>, <(float)0.0>>\" \
             ! capsfilter caps=\"audio/x-raw,channels=2,channel-mask=(bitmask)0x3\"",
            true,
        )
        .map(Cast::upcast)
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

/// A picture source up to its newest raw frame, not started yet.
struct Picture {
    capture: gst::Pipeline,
    grant: Option<CaptureStream>,
    loss: mpsc::UnboundedReceiver<crate::BroadcastEvent>,
}

impl Picture {
    fn new(source: SourceConfig, motion: bool, format: &'static str) -> Result<Self, String> {
        let (events, loss) = mpsc::unbounded_channel();
        let (fps, _) = rates(motion);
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
            format,
            (1920, 1080),
            fps,
        )
        .map_err(|_| ERROR)?;
        Ok(Self {
            capture,
            grant,
            loss,
        })
    }
}

/// A sound source up to what the encoder takes, not started yet.
fn sound_capture(input: gst::Element) -> Result<gst::Pipeline, String> {
    let capture = gst::parse::launch(
        "audioconvert name=convert ! audioresample ! audio/x-raw,format=S16LE,rate=48000,channels=2 \
         ! appsink name=frames sync=false max-buffers=4 drop=true emit-signals=true",
    )
    .map_err(|_| ERROR)?
    .downcast::<gst::Pipeline>()
    .map_err(|_| ERROR)?;
    capture.add(&input).map_err(|_| ERROR)?;
    input
        .link(&capture.by_name("convert").ok_or(ERROR)?)
        .map_err(|_| ERROR)?;
    Ok(capture)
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
        self.can_send(&source)?;
        let ScreenEncoder { motion, hardware } = encoder;
        let input = audio
            .as_deref()
            .map(|target| sound_source(matches!(source, SourceConfig::Synthetic(_)), target))
            .transpose()?;
        let format = if hardware.is_some() { "NV12" } else { "I420" };
        let Picture {
            capture,
            grant,
            loss,
        } = Picture::new(source, motion, format)?;
        let (_, kbps) = rates(motion);
        // A probe cannot reserve a hardware session. If the driver
        // refuses this encoder, retire it before announcing any track.
        // Retry the same selected source with software, never a new grant.
        let accelerated = if let Some(chain) = hardware {
            self.try_hardware(capture.clone(), chain).await.ok()
        } else {
            None
        };
        let (codec, video) = if let Some(track) = accelerated {
            let encoder = track.branch.bin.by_name("encoder").ok_or(ERROR)?;
            self.capture.rate_screen(VideoCodecId::Av1, &encoder, kbps);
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
            let encoder = branch.by_name("encoder").ok_or(ERROR)?;
            self.capture.rate_screen(VideoCodecId::Vp8, &encoder, kbps);
            (
                VideoCodecId::Vp8,
                self.attach(capture, branch, "clarity-screen")
                    .await
                    .map_err(|_| "VP8 attach failed")?,
            )
        };
        let sound = match input {
            Some(input) => Some(self.attach_sound(input).await?),
            None => None,
        };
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

    fn can_send(&self, source: &SourceConfig) -> Result<(), String> {
        if *self.capture.gate.lock().expect("microphone gate") == CaptureGate::Failed
            || matches!(source, SourceConfig::Idle)
            || self
                .peer
                .property::<rtc::WebRTCPeerConnectionState>("connection-state")
                != rtc::WebRTCPeerConnectionState::Connected
        {
            return Err("Screen requires connected publisher".into());
        }
        Ok(())
    }

    /// Open the next source of a running share up to its first picture. The
    /// share goes on meanwhile, also when this fails or is given up.
    /// `audio` is what [`Self::start_screen`] takes.
    pub async fn next_screen(
        &self,
        source: SourceConfig,
        audio: Option<String>,
        motion: bool,
        tracks: ScreenTracks,
    ) -> Result<ScreenSource, String> {
        self.can_send(&source)?;
        let input = audio
            .as_deref()
            .map(|target| sound_source(matches!(source, SourceConfig::Synthetic(_)), target))
            .transpose()?;
        let format = match tracks.codec {
            VideoCodecId::Av1 => "NV12",
            _ => "I420",
        };
        let Picture {
            capture,
            grant,
            loss,
        } = Picture::new(source, motion, format)?;
        let mut video = Input::new(capture)?.started().await?;
        // An app that is silent now can be heard later, so only a track that
        // has to be offered waits for sound.
        let sound = match input {
            None => NextSound::None,
            Some(input) if tracks.sound => {
                NextSound::Input(Input::new(sound_capture(input)?)?.started().await?)
            }
            Some(input) => {
                let mut track = self.attach_sound(input).await?;
                Self::await_sound(&mut track).await?;
                NextSound::Track(track)
            }
        };
        video.delivers().await?;
        Ok(ScreenSource {
            video,
            kbps: rates(motion).1,
            sound,
            grant,
            loss,
        })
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
        let mut track = self.attach(capture, bin, "clarity-av1").await?;
        Self::await_rtp(&mut track).await?;
        Ok(track)
    }

    async fn attach_sound(&self, input: gst::Element) -> Result<Track, String> {
        let capture = sound_capture(input)?;
        // Match the bundled microphone's Opus mapping. A distinct PT
        // negotiated locally but yielded silent playback through LiveKit.
        let branch = gst::parse::bin_from_description(
            "appsrc name=feed is-live=true format=time do-timestamp=true max-buffers=4 leaky-type=downstream \
             ! opusenc bitrate=96000 audio-type=generic inband-fec=true packet-loss-percentage=5 \
             ! rtpopuspay pt=111 ! application/x-rtp,media=audio,encoding-name=OPUS,clock-rate=48000,encoding-params=(string)2,payload=111 \
             ! valve name=gate",true).map_err(|_| ERROR)?;
        self.attach(capture, branch, "clarity-sound").await
    }

    async fn attach(
        &self,
        capture: gst::Pipeline,
        branch: gst::Bin,
        msid: &str,
    ) -> Result<Track, String> {
        let gate = branch.by_name("gate").ok_or(ERROR)?;
        let feed = branch.by_name("feed").ok_or(ERROR)?;
        let output = branch.static_pad("src").ok_or(ERROR)?;
        let mut input = Input::new(capture)?;
        let (faults, rx) = mpsc::unbounded_channel();
        let branch = Arc::new(Branch {
            bin: branch,
            gate,
            feed,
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
        input.feed(branch.clone());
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
        // Hold the startup packet upstream of the valve, so an idle
        // negotiation can finish without releasing even one packet.
        let block = branch
            .gate
            .static_pad("sink")
            .ok_or(ERROR)?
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
        let mut sender = Track {
            input: None,
            block: Some(block),
            first: ready,
            faults: Mutex::new(rx),
            parent: self.capture.bin.clone(),
            branch,
            pad,
        };
        sender.pad.set_property("msid", msid);
        let transceiver = sender
            .pad
            .property::<rtc::WebRTCRTPTransceiver>("transceiver");
        transceiver.set_property("direction", rtc::WebRTCRTPTransceiverDirection::Sendonly);
        transceiver.set_property("do-nack", msid != "clarity-sound");
        sender.parent.add(&sender.branch.bin).map_err(|_| ERROR)?;
        output.link(&sender.pad).map_err(|_| ERROR)?;
        sender
            .branch
            .bin
            .sync_state_with_parent()
            .map_err(|_| "Screen encoder activation failed")?;
        sender.input = Some(input.started().await?);
        Ok(sender)
    }

    /// Show another source to the people who watch, on the tracks they have.
    /// The one before it has stopped when this returns, and a paused share
    /// goes on only if watched. `next` was opened for these tracks.
    pub async fn change_screen(
        &self,
        screen: &mut ScreenSender,
        next: ScreenSource,
        watched: bool,
    ) -> Result<SoundChange, String> {
        match screen.change(next, watched) {
            Some(change) => Ok(change),
            None => Ok(SoundChange::Added(self.offer().await?)),
        }
    }

    pub async fn remove_screen(&self, screen: ScreenSender) -> Result<String, String> {
        drop(screen);
        self.offer().await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn a_missing_application_never_falls_back_to_the_default_device() {
        for target in ["", "0", "0001", "@DEFAULT_MONITOR@", "test-tone"] {
            assert!(sound_source(false, target).is_err());
        }
        assert!(sound_source(true, "1").is_err());
        #[cfg(windows)]
        assert!(sound_source(false, &std::process::id().to_string()).is_err());
    }

    fn pattern(width: u32, height: u32) -> SourceConfig {
        SourceConfig::Synthetic(crate::SyntheticSource {
            width,
            height,
            frame_rate: 15,
        })
    }

    /// Wait for a new picture, and for one of this size.
    async fn shows(sink: &crate::FrameSink, size: (u32, u32)) {
        sink.clear();
        tokio::time::timeout(Duration::from_secs(8), async {
            loop {
                let frame = sink.take();
                if frame.is_some_and(|f| (f.width, f.height) == size) {
                    return;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("no picture of {size:?}"));
    }

    #[tokio::test]
    async fn a_device_that_opens_slowly_does_not_hold_up_the_call() {
        crate::ensure_gstreamer().unwrap();
        let slow = || {
            let picture = Picture::new(pattern(320, 180), false, "I420").unwrap();
            // A start reports from the thread that waits for the device.
            let once = std::sync::Once::new();
            let bus = picture.capture.bus().unwrap();
            bus.set_sync_handler(move |_, _| {
                once.call_once(|| std::thread::sleep(Duration::from_millis(400)));
                gst::BusSyncReply::Drop
            });
            picture.capture
        };
        let mut opening = std::pin::pin!(Input::new(slow()).unwrap().started());
        let mut turns = 0;
        let mut input = loop {
            tokio::select! {
                opened = &mut opening => break opened.unwrap(),
                () = tokio::time::sleep(Duration::from_millis(10)) => turns += 1,
            }
        };
        assert!(turns > 5, "{turns}");
        input.delivers().await.unwrap();

        // Nobody waits for this one any more, so it ends once it is open.
        let capture = slow();
        let given_up = Input::new(capture.clone()).unwrap().started();
        let waited = tokio::time::timeout(Duration::from_millis(100), given_up);
        assert!(waited.await.is_err());
        let gave_up = Instant::now();
        while capture.ref_count() > 1 {
            assert!(gave_up.elapsed() < Duration::from_secs(10));
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert_eq!(capture.current_state(), gst::State::Null);
    }

    fn capture(track: &Track) -> gst::Pipeline {
        track.input.as_ref().unwrap().capture.clone()
    }

    async fn exchange(publisher: &VoicePublisher, viewer: &crate::VoiceReceiver, offer: &str) {
        let routed = offer.replace("msid:clarity-screen ", "msid:peer|TR_screen ");
        let answer = viewer.answer(&routed).await.unwrap();
        publisher.answer(&answer).await.unwrap();
    }

    /// A share of 320 by 180 that somebody watches. The encoder makes a whole
    /// picture only when it is asked for one. As in a call, the share ends
    /// before its publisher.
    struct Shown {
        sink: crate::FrameSink,
        screen: ScreenSender,
        viewer: crate::VoiceReceiver,
        publisher: VoicePublisher,
    }

    impl Shown {
        async fn new(preference: ScreenEncoding) -> Self {
            let (publisher, viewer) = connected_pair().await;
            let encoder = preference.prepare(false).await.unwrap();
            let (mut screen, offer) = publisher
                .start_screen(pattern(320, 180), None, encoder)
                .await
                .unwrap();
            let encoder = screen.video.branch.bin.by_name("encoder").unwrap();
            for (distance, endless) in [("keyframe-max-dist", i32::MAX), ("gop-size", -1)] {
                if encoder.has_property_with_type(distance, i32::static_type()) {
                    encoder.set_property(distance, endless);
                }
            }
            let sink = crate::FrameSink::default();
            viewer.set_screens(vec![("peer".into(), "TR_screen".into(), sink.clone())]);
            exchange(&publisher, &viewer, &offer).await;
            screen.begin();
            shows(&sink, (320, 180)).await;
            Self {
                sink,
                screen,
                viewer,
                publisher,
            }
        }

        /// What the viewer measured in this time.
        async fn sample(&self, ms: u64) -> crate::ScreenStats {
            tokio::time::sleep(Duration::from_millis(ms)).await;
            self.viewer.screen_stats().1[0].1
        }

        /// Wait until the viewer decodes nothing, because nobody looks.
        async fn look_away(&self) {
            let looked_away = Instant::now();
            while !self.sample(100).await.unseen {
                assert!(looked_away.elapsed() < Duration::from_secs(10));
            }
            // What the decoder still had when it was let go.
            self.sample(500).await;
        }

        /// Requests for a whole picture reach the encoder only if this says so.
        /// Like the media server, it takes no notice of a FIR.
        fn on_request(&self, passes: impl Fn() -> bool + Send + Sync + 'static) {
            let src = self.screen.video.branch.bin.static_pad("src").unwrap();
            src.add_probe(gst::PadProbeType::EVENT_UPSTREAM, move |_, info| {
                let request = info.event().and_then(|event| event.structure());
                let Some(request) = request.filter(|s| s.name() == "GstForceKeyUnit") else {
                    return gst::PadProbeReturn::Ok;
                };
                if request.get("all-headers") == Ok(false) && passes() {
                    return gst::PadProbeReturn::Ok;
                }
                // Dropping it makes GStreamer 1.22 unref it twice.
                gst::PadProbeReturn::Handled
            });
        }
    }

    #[tokio::test]
    async fn another_source_takes_over_a_running_share_without_a_new_offer() {
        for preference in [ScreenEncoding::Vp8, ScreenEncoding::Auto] {
            let Shown {
                publisher,
                viewer: _viewer,
                mut screen,
                sink,
            } = Shown::new(preference).await;

            let refused = publisher
                .next_screen(pattern(640, 360), Some("1".into()), false, screen.tracks())
                .await;
            assert!(refused.is_err());
            let next = publisher
                .next_screen(pattern(640, 360), None, true, screen.tracks())
                .await
                .unwrap();
            shows(&sink, (320, 180)).await;
            let before = capture(&screen.video);
            let change = publisher
                .change_screen(&mut screen, next, true)
                .await
                .unwrap();
            assert_eq!(change, SoundChange::None);
            assert_eq!(before.current_state(), gst::State::Null);
            shows(&sink, (640, 360)).await;
            let encoder = screen.video.branch.bin.by_name("encoder").unwrap();
            match screen.codec() {
                VideoCodecId::Av1 => assert_eq!(encoder.property::<u32>("bitrate"), 6000),
                _ => assert_eq!(encoder.property::<i32>("target-bitrate"), 6_000_000),
            }

            // Nobody watching a paused share has to do anything either.
            screen.pause(true);
            let next = publisher
                .next_screen(pattern(320, 180), None, false, screen.tracks())
                .await
                .unwrap();
            assert!(screen.video.branch.gate.property::<bool>("drop"));
            let change = publisher
                .change_screen(&mut screen, next, true)
                .await
                .unwrap();
            assert_eq!(change, SoundChange::None);
            assert!(!screen.video.branch.gate.property::<bool>("drop"));
            shows(&sink, (320, 180)).await;
            assert!(!screen.lost());
            assert!(publisher.open_gain());

            // The source on show is the one whose loss counts.
            let now = capture(&screen.video);
            now.bus().unwrap().post(gst::message::Eos::new()).unwrap();
            assert!(screen.lost());
        }
    }

    /// Packets go on, so the picture is back as soon as somebody looks again.
    #[tokio::test]
    async fn a_watched_screen_is_decoded_only_while_somebody_looks() {
        for preference in [ScreenEncoding::Vp8, ScreenEncoding::Auto] {
            let shown = Shown::new(preference).await;
            shown.look_away().await;
            let unseen = shown.sample(1000).await;
            assert!(unseen.unseen && unseen.kbps > 0);
            assert_eq!(unseen.decoded_frames, 0);

            let looked = Instant::now();
            assert!(shown.sink.take().is_some(), "the last picture until then");
            shows(&shown.sink, (320, 180)).await;
            let codec = shown.screen.codec();
            eprintln!("{codec:?} is back after {:?}", looked.elapsed());
            assert!(!shown.sample(0).await.unseen);
        }
    }

    /// A still screen sends hardly anything until then.
    #[tokio::test]
    async fn somebody_who_looks_again_asks_for_a_whole_picture_before_any_packet_comes() {
        let shown = Shown::new(ScreenEncoding::Vp8).await;
        shown.look_away().await;
        shown.screen.pause(true);
        while shown.sample(300).await.kbps > 0 {}
        let (asked, mut requests) = mpsc::unbounded_channel();
        shown.on_request(move || asked.send(()).is_ok());
        shown.sink.take();
        let request = tokio::time::timeout(Duration::from_secs(5), requests.recv());
        request.await.expect("a request").unwrap();
        assert_eq!(shown.sample(0).await.kbps, 0);
    }

    /// The media server passes on one request and ignores the next ones for
    /// half a second, also when the first was that of another viewer.
    #[tokio::test]
    async fn a_request_that_the_media_server_ignores_is_soon_repeated() {
        for preference in [ScreenEncoding::Vp8, ScreenEncoding::Auto] {
            let shown = Shown::new(preference).await;
            shown.look_away().await;
            let (passed, mut requests) = mpsc::unbounded_channel();
            let looked = Instant::now();
            shown.on_request(move || {
                let after = looked.elapsed();
                after > Duration::from_millis(500) && passed.send(after).is_ok()
            });
            shown.sink.take();
            let request = tokio::time::timeout(Duration::from_secs(10), requests.recv());
            let after = request.await.expect("another request").unwrap();
            assert!(after < Duration::from_millis(900), "{after:?}");
            shows(&shown.sink, (320, 180)).await;
        }
    }

    #[tokio::test]
    async fn a_decoder_ends_as_soon_as_nobody_watches_its_screen() {
        let shown = Shown::new(ScreenEncoding::Vp8).await;
        let watch = |sinks: &[&crate::FrameSink]| {
            let screen =
                |sink: &&crate::FrameSink| ("peer".into(), "TR_screen".into(), (*sink).clone());
            shown.viewer.set_screens(sinks.iter().map(screen).collect());
        };
        let first = shown.viewer.screen_decoder().unwrap().downgrade();
        // The same again, as after every change in a call.
        watch(&[&shown.sink]);
        shows(&shown.sink, (320, 180)).await;
        assert!(first.upgrade().is_some());

        // A pause does the same. Packets of this screen still come.
        watch(&[]);
        let since = Instant::now();
        while first.upgrade().is_some() {
            assert!(since.elapsed() < Duration::from_secs(10), "it goes on");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        watch(&[&shown.sink]);
        shows(&shown.sink, (320, 180)).await;
    }

    #[tokio::test]
    async fn a_change_of_source_brings_takes_away_and_returns_sound() {
        let (publisher, viewer) = connected_pair().await;
        let encoder = ScreenEncoding::Vp8.prepare(false).await.unwrap();
        let (mut screen, offer) = publisher
            .start_screen(pattern(320, 180), None, encoder)
            .await
            .unwrap();
        exchange(&publisher, &viewer, &offer).await;
        screen.begin();
        let next = async |screen: &ScreenSender, sound: bool| {
            let sound = sound.then(|| "test-tone".into());
            publisher
                .next_screen(pattern(320, 180), sound, false, screen.tracks())
                .await
                .unwrap()
        };

        // Giving up on a source with the first sound leaves nothing behind.
        drop(next(&screen, true).await);
        assert!(!screen.tracks().sound);
        assert!(!screen.lost());

        let source = next(&screen, true).await;
        let change = publisher
            .change_screen(&mut screen, source, true)
            .await
            .unwrap();
        let SoundChange::Added(offer) = change else {
            panic!("the first sound needs a track");
        };
        assert!(offer.contains("msid:clarity-screen "));
        assert!(offer.contains("msid:clarity-sound "));
        exchange(&publisher, &viewer, &offer).await;
        let sent = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let seen = sent.clone();
        let sound = screen.sound.as_ref().unwrap();
        sound
            .branch
            .bin
            .static_pad("src")
            .unwrap()
            .add_probe(gst::PadProbeType::BUFFER, move |_, _| {
                seen.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                gst::PadProbeReturn::Ok
            })
            .unwrap();
        let first = capture(sound);
        screen.begin();
        // How many packets of sound leave in half a second, once the encoder
        // has nothing left of what came before.
        let packets = async || {
            tokio::time::sleep(Duration::from_millis(300)).await;
            sent.store(0, std::sync::atomic::Ordering::Relaxed);
            tokio::time::sleep(Duration::from_millis(500)).await;
            sent.load(std::sync::atomic::Ordering::Relaxed)
        };
        assert!(packets().await > 5);

        let source = next(&screen, false).await;
        let change = publisher
            .change_screen(&mut screen, source, true)
            .await
            .unwrap();
        assert_eq!(change, SoundChange::Silent);
        assert_eq!(first.current_state(), gst::State::Null);
        assert_eq!(packets().await, 0);
        assert!(!screen.lost());

        let source = next(&screen, true).await;
        let change = publisher
            .change_screen(&mut screen, source, true)
            .await
            .unwrap();
        assert_eq!(change, SoundChange::Heard);
        assert!(packets().await > 5);
        assert!(!screen.lost());

        let sdp = publisher.remove_screen(screen).await.unwrap();
        assert!(!sdp.contains("msid:clarity-screen "));
        assert!(!sdp.contains("msid:clarity-sound "));
        exchange(&publisher, &viewer, &sdp).await;
    }

    #[tokio::test]
    async fn retirement_stops_active_and_pending_shares_before_worker_cleanup() {
        for active in [true, false] {
            let (publisher, viewer) = connected_pair().await;
            let source = || pattern(320, 180);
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
        let mut track = publisher.attach_sound(input.clone()).await.unwrap();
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
        let (viewer, mut rx) = crate::VoiceReceiver::new(&ice, crate::VoiceOutput::Test).unwrap();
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

    /// Count packets entering the server transport after the routing probe.
    /// Negotiation and capture can both continue while this count is idle.
    fn packets(track: &Track) -> Arc<AtomicUsize> {
        let count = Arc::new(AtomicUsize::new(0));
        let sent = count.clone();
        track
            .pad
            .add_probe(
                gst::PadProbeType::BUFFER | gst::PadProbeType::BUFFER_LIST,
                move |_, _| {
                    sent.fetch_add(1, Ordering::Relaxed);
                    gst::PadProbeReturn::Ok
                },
            )
            .unwrap();
        count
    }

    #[tokio::test]
    async fn peer_routing_withholds_screen_and_sound_from_livekit_until_forwarded() {
        use clarity_protocol::PeerSource;
        let (publisher, viewer) = connected_pair().await;
        let outputs = publisher.peer_outputs().unwrap();
        let mic = PeerSource::Microphone;
        outputs.forward(std::slice::from_ref(&mic));
        let encoder = ScreenEncoding::Vp8.prepare(false).await.unwrap();
        let (mut screen, offer) = publisher
            .start_screen(pattern(320, 180), Some("test-tone".into()), encoder)
            .await
            .unwrap();
        let video = packets(&screen.video);
        let sound = packets(screen.sound.as_ref().unwrap());
        let sent = || (video.load(Ordering::Relaxed), sound.load(Ordering::Relaxed));
        exchange(&publisher, &viewer, &offer).await;
        screen.begin();
        tokio::time::sleep(Duration::from_millis(500)).await;
        assert_eq!(sent(), (0, 0));
        for _ in 0..2 {
            let before = sent();
            outputs.forward(&[
                mic.clone(),
                PeerSource::Screen {
                    id: "TR_screen".into(),
                    sound: true,
                },
            ]);
            tokio::time::timeout(Duration::from_secs(5), async {
                while sent().0 == before.0 || sent().1 == before.1 {
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
            })
            .await
            .unwrap();
            outputs.forward(std::slice::from_ref(&mic));
            // Let a packet already inside a streaming callback finish.
            tokio::time::sleep(Duration::from_millis(100)).await;
            let stopped = sent();
            tokio::time::sleep(Duration::from_millis(500)).await;
            assert_eq!(sent(), stopped);
        }
    }

    #[tokio::test]
    async fn unwatched_screen_and_its_sound_send_no_rtp_to_the_server() {
        let (publisher, viewer) = connected_pair().await;
        let encoder = ScreenEncoding::Vp8.prepare(false).await.unwrap();
        let (mut screen, offer) = publisher
            .start_screen(pattern(320, 180), Some("test-tone".into()), encoder)
            .await
            .unwrap();
        let video = packets(&screen.video);
        let sound = packets(screen.sound.as_ref().unwrap());
        let sent = || (video.load(Ordering::Relaxed), sound.load(Ordering::Relaxed));
        exchange(&publisher, &viewer, &offer).await;
        screen.pause(true);
        screen.begin();
        tokio::time::sleep(Duration::from_millis(500)).await;
        assert_eq!(sent(), (0, 0));
        let next = publisher
            .next_screen(
                pattern(640, 360),
                Some("test-tone".into()),
                false,
                screen.tracks(),
            )
            .await
            .unwrap();
        let changed = publisher
            .change_screen(&mut screen, next, false)
            .await
            .unwrap();
        assert_eq!(changed, SoundChange::Heard);
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert_eq!(sent(), (0, 0));
        for _ in 0..2 {
            let before = sent();
            screen.pause(false);
            tokio::time::timeout(Duration::from_secs(5), async {
                while sent().0 == before.0 || sent().1 == before.1 {
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
            })
            .await
            .unwrap();
            screen.pause(true);
            // Let a packet already inside a streaming callback finish.
            tokio::time::sleep(Duration::from_millis(100)).await;
            let stopped = sent();
            tokio::time::sleep(Duration::from_millis(500)).await;
            assert_eq!(sent(), stopped);
        }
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
            let source = pattern(320, 180);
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
                    first.ends_with(" 96 97 102 103"),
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
                assert!(!sink.is_unread());
                continue;
            }
            screen.begin();
            tokio::time::timeout(Duration::from_secs(8), async {
                while !sink.is_unread() {
                    tokio::time::sleep(Duration::from_millis(25)).await;
                }
            })
            .await
            .unwrap_or_else(|_| panic!("missing {:?} frame round {round}", screen.codec()));
            let frame = sink.take().unwrap();
            assert_eq!((frame.width, frame.height), (320, 180));
            screen.pause(true);
            assert!(screen.video.branch.gate.property::<bool>("drop"));
            if let Some(sound) = &screen.sound {
                assert!(sound.branch.gate.property::<bool>("drop"));
            }
            screen.pause(false);
            let pipeline = capture(&screen.video);
            let audio = screen.sound.as_ref().map(capture);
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
