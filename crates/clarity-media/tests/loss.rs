//! Rooms and calls on a network that loses packets, with pictures that are
//! computed from their number. A picture that merely decodes proves nothing.
//!
//! `measure_a_room` and `measure_a_call` print what a viewer sees on a worse
//! network, for example when 2 % of the packets get lost, five in a row:
//!
//! ```sh
//! LOSS_PERCENT=2 LOSS_RUN=5 cargo test --locked -p clarity-media --test loss \
//!   measure_a_room -- --ignored --exact --nocapture
//! ```
//!
//! They also read `LOSS_CODEC`, `LOSS_KBPS`, `LOSS_SECONDS` and the other
//! settings below.
use clarity_media::{
    AudioCapture, Broadcast, BroadcastConfig, BroadcastEvent, EncoderSettings, FrameSink, Playback,
    PlaybackConfig, PlaybackEvent, ScreenEncoding, ScreenSender, SenderStats, SourceConfig,
    StreamStats, SyntheticSource, VideoCodecId, VoiceInput, VoiceOutput, VoicePublisher,
    VoiceReceiver, VoiceRxEvent, VoiceTxEvent,
};
use clarity_protocol::IceConfiguration;
use gstreamer::{self as gst, prelude::*};
use lossy::{Chance, Lossy, Rule};
use picture::Shown;
use std::{
    collections::HashSet,
    sync::{
        Arc, LazyLock, Mutex,
        atomic::{AtomicBool, AtomicU32, Ordering::Relaxed},
        mpsc,
    },
    time::{Duration, Instant},
};
use tokio::sync::mpsc::UnboundedReceiver;

#[path = "../../test-support/headless.rs"]
mod headless;
#[path = "../../test-support/lossy.rs"]
mod lossy;
#[path = "../../test-support/picture.rs"]
mod picture;

const OPUS: u8 = 111;

/// What this process sends and receives, seen from inside its elements. Every
/// test has a process of its own, see [`alone`].
static SEEN: LazyLock<Eyes> = LazyLock::new(Eyes::default);

#[derive(Default)]
struct Eyes {
    /// When each picture was painted. Its number is the index.
    painted: Mutex<Vec<Instant>>,
    /// Whole pictures that left the encoder, and the requests for one.
    whole: AtomicU32,
    asked: AtomicU32,
    /// Where the packets of each source wait for lost ones.
    queues: Mutex<Vec<gst::Element>>,
    /// The encoders make no whole picture unless they are asked for one.
    only_asked: AtomicBool,
}

mod eyes {
    use super::*;
    use gst::{glib, subclass::prelude::*};

    #[derive(Default)]
    pub struct Tracer;

    #[glib::object_subclass]
    impl ObjectSubclass for Tracer {
        const NAME: &'static str = "LossTestTracer";
        type Type = super::Tracer;
        type ParentType = gst::Tracer;
    }

    impl ObjectImpl for Tracer {
        fn constructed(&self) {
            self.parent_constructed();
            self.register_hook(TracerHook::ElementChangeStatePre);
        }
    }

    impl GstObjectImpl for Tracer {}

    impl TracerImpl for Tracer {
        fn element_change_state_pre(&self, _: u64, element: &gst::Element, to: gst::StateChange) {
            let Some(factory) = element
                .factory()
                .filter(|_| to == gst::StateChange::NullToReady)
            else {
                return;
            };
            match factory.name().as_str() {
                "vp8enc" | "vp9enc" | "nvav1enc" => {
                    for (distance, endless) in [("keyframe-max-dist", i32::MAX), ("gop-size", -1)] {
                        if SEEN.only_asked.load(Relaxed) && element.has_property(distance) {
                            element.set_property(distance, endless);
                        }
                    }
                    paint(&element.static_pad("sink").unwrap());
                    count(&element.static_pad("src").unwrap());
                }
                "rtpjitterbuffer" => SEEN.queues.lock().unwrap().push(element.clone()),
                _ => {}
            }
        }
    }

    /// Puts a computed picture in the place of every raw one.
    fn paint(pad: &gst::Pad) {
        pad.add_probe(gst::PadProbeType::BUFFER, |pad, info| {
            let caps = pad.current_caps().expect("a format before the pictures");
            let side = |name| caps.structure(0).unwrap().get::<i32>(name).unwrap() as usize;
            let (width, height) = (side("width"), side("height"));
            if width < 512 {
                // The program tries out its encoders with smaller ones.
                return gst::PadProbeReturn::Ok;
            }
            let mut painted = SEEN.painted.lock().unwrap();
            let mut planes = picture::paint(painted.len() as u32, width, height);
            // I420 or NV12, both without a color.
            planes.resize(width * height * 3 / 2, 128);
            painted.push(Instant::now());
            let raw = info.buffer_mut().unwrap();
            let mut picture = gst::Buffer::from_mut_slice(planes);
            let all = gst::BufferCopyFlags::FLAGS | gst::BufferCopyFlags::TIMESTAMPS;
            raw.copy_into(picture.get_mut().unwrap(), all, ..).unwrap();
            *raw = picture;
            gst::PadProbeReturn::Ok
        });
    }

    fn count(pad: &gst::Pad) {
        let kind = gst::PadProbeType::BUFFER | gst::PadProbeType::EVENT_UPSTREAM;
        pad.add_probe(kind, |_, info| {
            if let Some(picture) = info.buffer() {
                let delta = picture.flags().contains(gst::BufferFlags::DELTA_UNIT);
                SEEN.whole.fetch_add(u32::from(!delta), Relaxed);
            } else if info
                .event()
                .and_then(|event| event.structure())
                .is_some_and(|event| event.name() == "GstForceKeyUnit")
            {
                SEEN.asked.fetch_add(1, Relaxed);
            }
            gst::PadProbeReturn::Ok
        });
    }
}

gst::glib::wrapper! {
    pub struct Tracer(ObjectSubclass<eyes::Tracer>) @extends gst::Tracer, gst::Object;
}

/// Looks at every picture that reaches `slot`, until nobody holds that.
fn watch(slot: &FrameSink) -> mpsc::Receiver<(Instant, Shown)> {
    let (arrive, arrivals) = mpsc::channel();
    let (show, shown) = mpsc::channel();
    slot.wake_with(move || {
        let _ = arrive.send(Instant::now());
    });
    let slot = Arc::downgrade(slot);
    std::thread::spawn(move || {
        for at in arrivals {
            let Some(frame) = slot.upgrade().and_then(|slot| slot.take()) else {
                continue;
            };
            let look = picture::look(frame.width as usize, frame.height as usize, &frame.data);
            let _ = show.send((at, look));
        }
    });
    shown
}

/// The formats that send a packet again, as a description names them.
fn resent(sdp: &str) -> HashSet<u8> {
    sdp.lines()
        .filter_map(|line| line.strip_prefix("a=rtpmap:")?.split_once(' '))
        .filter(|(_, name)| name.starts_with("rtx/"))
        .filter_map(|(format, _)| format.parse().ok())
        .collect()
}

/// What a packet carries.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Load {
    Picture,
    Sound,
    /// Either of them, sent again.
    Again,
    /// Reports of the sender, and the connection itself.
    Rest,
    /// Whatever the receiver says, above all its requests.
    Back,
}

/// Packets and bytes that went from the sender into the network.
#[derive(Clone, Debug, Default)]
struct Traffic {
    video: (u32, u64),
    again: (u32, u64),
    sound: (u32, u64),
    /// When a packet with a new part of a picture got lost.
    lost: Vec<Instant>,
}

type Loses = Box<dyn FnMut(Load) -> bool + Send>;

/// A network that loses nothing until it is told what to lose.
#[derive(Clone)]
struct Weather {
    loses: Arc<Mutex<Loses>>,
    /// The formats that send something again.
    again: Arc<Mutex<HashSet<u8>>>,
    traffic: Arc<Mutex<Traffic>>,
}

impl Weather {
    fn calm() -> Self {
        Self {
            loses: Arc::new(Mutex::new(Box::new(|_| false))),
            again: Arc::default(),
            traffic: Arc::default(),
        }
    }

    fn turns(&self, loses: impl FnMut(Load) -> bool + Send + 'static) {
        *self.loses.lock().unwrap() = Box::new(loses);
    }

    fn network(&self, takes: Duration) -> Lossy {
        Lossy::new(self.rule(takes, false), self.rule(takes, true))
    }

    fn rule(&self, takes: Duration, back: bool) -> Rule {
        let sky = self.clone();
        Box::new(move |packet| {
            let load = match packet.format {
                _ if back => Load::Back,
                None => Load::Rest,
                Some(OPUS) => Load::Sound,
                Some(format) if sky.again.lock().unwrap().contains(&format) => Load::Again,
                Some(_) => Load::Picture,
            };
            let lost = (sky.loses.lock().unwrap())(load);
            sky.count(load, packet.bytes, lost);
            (!lost).then_some(takes)
        })
    }

    fn count(&self, load: Load, bytes: usize, lost: bool) {
        let mut traffic = self.traffic.lock().unwrap();
        let count = match load {
            Load::Picture => &mut traffic.video,
            Load::Again => &mut traffic.again,
            Load::Sound => &mut traffic.sound,
            Load::Rest | Load::Back => return,
        };
        count.0 += 1;
        count.1 += bytes as u64;
        if lost && load == Load::Picture {
            traffic.lost.push(Instant::now());
        }
    }
}

/// Loses this share of everything on both ways, in runs of this length.
fn at_random(share: f64, run: u32) -> impl FnMut(Load) -> bool + Send + 'static {
    let mut there = Chance::new(share, run, 11);
    let mut back = Chance::new(share, run, 12);
    move |load| match load {
        Load::Back => back.strikes(),
        _ => there.strikes(),
    }
}

/// What a viewer saw between two moments.
#[derive(Debug)]
struct Sight {
    pictures: usize,
    smeared: Duration,
    /// The pauses of more than a tenth of a second. An old picture that is
    /// shown again doesn't end one.
    still: Duration,
    longest: Duration,
    /// From a loss to the next clean picture that was painted after it.
    healed: Vec<Duration>,
    /// From the painting of a picture until it was shown.
    delays: Vec<Duration>,
}

fn sight(shown: &[(Instant, Shown)], lost: &[Instant], from: Instant, until: Instant) -> Sight {
    let painted = SEEN.painted.lock().unwrap();
    let mut sight = Sight {
        pictures: 0,
        smeared: Duration::ZERO,
        still: Duration::ZERO,
        longest: Duration::ZERO,
        healed: Vec::new(),
        delays: Vec::new(),
    };
    let mut newest = None;
    let mut news = shown.to_vec();
    news.retain(|(_, look)| match look {
        Shown::Clean(number) => {
            let new = Some(*number) > newest;
            newest = newest.max(Some(*number));
            new
        }
        Shown::Smeared(_) => true,
    });
    let ends = news.iter().skip(1).map(|next| next.0).chain([until]);
    for ((at, look), end) in news.iter().zip(ends) {
        if end <= from || *at >= until {
            continue;
        }
        let stood = end.min(until) - (*at).max(from);
        sight.pictures += 1;
        sight.longest = sight.longest.max(stood);
        if stood > Duration::from_millis(100) {
            sight.still += stood;
        }
        match look {
            Shown::Smeared(_) => sight.smeared += stood,
            Shown::Clean(number) => sight.delays.push(*at - painted[*number as usize]),
        }
    }
    sight.delays.sort();
    let mut healthy = from;
    for &loss in lost.iter().filter(|&&loss| loss < until) {
        if loss < healthy {
            continue;
        }
        let next = shown.iter().find(|(at, look)| {
            matches!(look, Shown::Clean(number) if *at > loss && painted[*number as usize] >= loss)
        });
        healthy = next.map_or(until, |(at, _)| *at);
        sight.healed.push(healthy - loss);
    }
    sight.healed.sort();
    sight
}

/// The value that `part` of the sorted ones do not exceed, in milliseconds.
fn part(sorted: &[Duration], part: f64) -> f64 {
    let index = (sorted.len() as f64 * part).ceil() as usize;
    let value = sorted.get(index.clamp(1, sorted.len().max(1)) - 1);
    value.map_or(f64::NAN, |value| value.as_secs_f64() * 1000.0)
}

fn no_ice() -> IceConfiguration {
    IceConfiguration {
        expires_at: "2099-01-01T00:00:00Z".into(),
        ice_servers: vec![],
    }
}

/// Lets the eyes into every element from now on.
fn open_eyes() {
    clarity_media::ensure_gstreamer().unwrap();
    static TRACER: Mutex<Option<Tracer>> = Mutex::new(None);
    *TRACER.lock().unwrap() = Some(gst::glib::Object::new());
}

/// A picture on its way through a bad network.
trait Link {
    /// Passes on what both sides say, for this long.
    async fn pump(&mut self, duration: Duration);
    fn shown(&self) -> Vec<(Instant, Shown)>;
    fn weather(&self) -> &Weather;
    /// What both sides say about the loss.
    fn told(&self) -> String;
}

const VIEWER: &str = "viewer";

struct Room {
    host: Broadcast,
    outgoing: UnboundedReceiver<BroadcastEvent>,
    viewer: Playback,
    incoming: UnboundedReceiver<PlaybackEvent>,
    network: Lossy,
    weather: Weather,
    shown: mpsc::Receiver<(Instant, Shown)>,
    _frames: FrameSink,
    stats: StreamStats,
    sender: Vec<SenderStats>,
}

impl Room {
    fn open(
        codec: VideoCodecId,
        source: SyntheticSource,
        encoding: EncoderSettings,
        weather: Weather,
        network: Lossy,
    ) -> Self {
        open_eyes();
        let ice = no_ice();
        let (host, outgoing) = Broadcast::start(BroadcastConfig {
            source: SourceConfig::Synthetic(source),
            audio: AudioCapture::SystemMix,
            video_codecs: vec![codec],
            frame_rate: 30,
            ice: ice.clone(),
            force_relay: false,
            preview_frames: None,
            capture_ceiling: None,
        })
        .unwrap();
        host.add_viewer(VIEWER, encoding).unwrap();
        let frames = FrameSink::default();
        let shown = watch(&frames);
        let (viewer, incoming) = Playback::start(PlaybackConfig {
            frames: Some(frames.clone()),
            native: None,
            audio_samples: Some(Default::default()),
            ice,
            force_relay: false,
        })
        .unwrap();
        Self {
            host,
            outgoing,
            viewer,
            incoming,
            network,
            weather,
            shown,
            _frames: frames,
            stats: Default::default(),
            sender: Vec::new(),
        }
    }

    fn close(self) {
        self.viewer.close();
        self.host.close();
        assert!(clarity_media::drain_teardowns(Duration::from_secs(30)));
    }
}

impl Link for Room {
    async fn pump(&mut self, duration: Duration) {
        let deadline = tokio::time::Instant::now() + duration;
        loop {
            tokio::select! {
                _ = tokio::time::sleep_until(deadline) => break,
                event = self.outgoing.recv() => match event.expect("broadcast stays alive") {
                    BroadcastEvent::Offer { sdp, .. } => {
                        self.weather.again.lock().unwrap().extend(resent(&sdp));
                        self.viewer.accept_offer(&sdp).unwrap();
                    }
                    BroadcastEvent::IceCandidate { candidate, sdp_m_line_index, .. } => {
                        if let Some(candidate) = self.network.to_receiver(&candidate) {
                            self.viewer.add_remote_candidate(sdp_m_line_index, &candidate);
                        }
                    }
                    BroadcastEvent::ViewerStats { stats, .. } => self.sender.push(stats),
                    BroadcastEvent::Ended { reason } => panic!("broadcast ended: {reason}"),
                    _ => {}
                },
                event = self.incoming.recv() => match event.expect("viewer stays alive") {
                    PlaybackEvent::Answer { sdp } => {
                        self.host.accept_answer(VIEWER, &sdp).unwrap();
                    }
                    PlaybackEvent::IceCandidate { candidate, sdp_m_line_index } => {
                        if let Some(candidate) = self.network.to_sender(&candidate) {
                            self.host.add_remote_candidate(VIEWER, sdp_m_line_index, &candidate);
                        }
                    }
                    PlaybackEvent::Stats(stats) => self.stats = stats,
                    PlaybackEvent::Ended { reason } => panic!("playback ended: {reason}"),
                    _ => {}
                },
            }
        }
    }

    fn shown(&self) -> Vec<(Instant, Shown)> {
        self.shown.try_iter().collect()
    }

    fn weather(&self) -> &Weather {
        &self.weather
    }

    fn told(&self) -> String {
        let sender = self.sender.last();
        let targets: Vec<_> = self.sender.iter().map(|stats| stats.target_kbps).collect();
        format!(
            "{:?} | viewer lost {:?} of {:?} | host lost {:?} of {:?} | target {targets:?}",
            self.stats.audio,
            self.stats.packets_lost,
            self.stats.packets_received,
            sender.and_then(|stats| stats.packets_lost),
            sender.and_then(|stats| stats.packets_sent),
        )
    }
}

/// A shared screen in a call, without a server between the two people.
struct Call {
    publisher: VoicePublisher,
    outgoing: UnboundedReceiver<VoiceTxEvent>,
    receiver: VoiceReceiver,
    incoming: UnboundedReceiver<VoiceRxEvent>,
    network: Lossy,
    weather: Weather,
    shown: mpsc::Receiver<(Instant, Shown)>,
    frames: FrameSink,
    screen: Option<ScreenSender>,
    connected: bool,
    /// The loss of the screen, as the app samples it.
    sampled: Instant,
    losses: Vec<Option<f64>>,
}

impl Call {
    async fn open(
        encoding: ScreenEncoding,
        source: SyntheticSource,
        weather: Weather,
        network: Lossy,
    ) -> Self {
        open_eyes();
        let ice = no_ice();
        let (publisher, outgoing) = VoicePublisher::new(&ice, VoiceInput::TEST).unwrap();
        let (receiver, incoming) = VoiceReceiver::new(&ice, VoiceOutput::Test).unwrap();
        let frames = FrameSink::default();
        let mut call = Self {
            publisher,
            outgoing,
            receiver,
            incoming,
            network,
            weather,
            shown: watch(&frames),
            frames,
            screen: None,
            connected: false,
            sampled: Instant::now(),
            losses: Vec::new(),
        };
        let offer = call.publisher.offer().await.unwrap();
        call.exchange(&offer).await;
        let patience = Instant::now() + Duration::from_secs(10);
        while !call.connected {
            assert!(Instant::now() < patience, "no connection");
            call.pump(Duration::from_millis(20)).await;
        }
        let encoder = encoding.prepare(false).await.unwrap();
        let source = SourceConfig::Synthetic(source);
        let sound = Some("test-tone".into());
        let started = call.publisher.start_screen(source, sound, encoder).await;
        let (mut screen, offer) = started.unwrap();
        let slot = ("peer".into(), "TR_screen".into(), call.frames.clone());
        call.receiver.set_screens(vec![slot]);
        call.exchange(&offer).await;
        screen.begin();
        call.screen = Some(screen);
        call
    }

    async fn exchange(&self, offer: &str) {
        self.weather.again.lock().unwrap().extend(resent(offer));
        let routed = offer.replace("msid:clarity-screen ", "msid:peer|TR_screen ");
        let answer = self.receiver.answer(&routed).await.unwrap();
        self.publisher.answer(&answer).await.unwrap();
    }

    fn close(self) {
        drop((self.screen, self.publisher, self.receiver));
        assert!(clarity_media::drain_teardowns(Duration::from_secs(30)));
    }
}

impl Link for Call {
    async fn pump(&mut self, duration: Duration) {
        let deadline = tokio::time::Instant::now() + duration;
        loop {
            tokio::select! {
                _ = tokio::time::sleep_until(deadline) => break,
                event = self.outgoing.recv() => match event.expect("publisher stays alive") {
                    VoiceTxEvent::Candidate { line, value } => {
                        if let Some(candidate) = self.network.to_receiver(&value) {
                            self.receiver.candidate(line, &candidate);
                        }
                    }
                    VoiceTxEvent::Connected => self.connected = true,
                    VoiceTxEvent::TransportLost | VoiceTxEvent::Failed => panic!("publisher failed"),
                    _ => {}
                },
                event = self.incoming.recv() => match event.expect("receiver stays alive") {
                    VoiceRxEvent::Candidate { line, value } => {
                        if let Some(candidate) = self.network.to_sender(&value) {
                            self.publisher.candidate(line, &candidate);
                        }
                    }
                    VoiceRxEvent::TransportLost | VoiceRxEvent::Failed => panic!("receiver failed"),
                    _ => {}
                },
            }
        }
        if self.sampled.elapsed() >= Duration::from_secs(2) {
            self.sampled = Instant::now();
            self.publisher.sample_bitrate();
            let (_, screens) = self.receiver.screen_stats();
            let loss = screens.first().and_then(|(_, stats)| stats.loss);
            self.losses.push(loss.map(|loss| loss.fraction()));
        }
    }

    fn shown(&self) -> Vec<(Instant, Shown)> {
        self.shown.try_iter().collect()
    }

    fn weather(&self) -> &Weather {
        &self.weather
    }

    fn told(&self) -> String {
        let losses: Vec<_> = self
            .losses
            .iter()
            .map(|loss| loss.map_or("-".into(), |loss| format!("{:.1}", loss * 100.0)))
            .collect();
        format!("loss of the screen {}", losses.join(" "))
    }
}

fn setting<T: std::str::FromStr>(name: &str, usual: T) -> T {
    let set = std::env::var(name)
        .ok()
        .and_then(|value| value.parse().ok());
    set.unwrap_or(usual)
}

fn half_way() -> Duration {
    Duration::from_millis(setting("LOSS_DELAY", 20))
}

fn source() -> SyntheticSource {
    SyntheticSource {
        width: setting("LOSS_WIDTH", 1280),
        height: setting("LOSS_HEIGHT", 720),
        frame_rate: 30,
    }
}

/// Whether this process is the one for a test, where nothing else runs.
fn alone(test: &str) -> bool {
    !headless::ran_in_child(test, &[("CLARITY_LOCAL_MEDIA", "1")])
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "a measurement that prints its numbers"]
async fn measure_a_room() {
    if !alone("measure_a_room") {
        return;
    }
    let codec = VideoCodecId::parse(&setting("LOSS_CODEC", "vp8".to_owned())).unwrap();
    let encoding = EncoderSettings {
        bitrate_kbps: setting("LOSS_KBPS", 4000),
        adaptive: setting("LOSS_ADAPTIVE", 1) == 1,
    };
    let weather = Weather::calm();
    let network = weather.network(half_way());
    let mut room = Room::open(codec, source(), encoding, weather, network);
    measure(&mut room, &format!("ROOM {}", codec.id())).await;
    room.close();
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "a measurement that prints its numbers"]
async fn measure_a_call() {
    if !alone("measure_a_call") {
        return;
    }
    let encoding = match setting("LOSS_CODEC", "vp8".to_owned()).as_str() {
        "vp8" => ScreenEncoding::Vp8,
        _ => ScreenEncoding::Auto,
    };
    let weather = Weather::calm();
    let network = weather.network(half_way());
    let mut call = Call::open(encoding, source(), weather, network).await;
    let codec = call.screen.as_ref().unwrap().codec();
    measure(&mut call, &format!("CALL {}", codec.id())).await;
    call.close();
}

/// Goes on until this is so. Returns what was shown meanwhile.
async fn until<L: Link>(
    link: &mut L,
    so: impl Fn(&L, &[(Instant, Shown)]) -> bool,
) -> Vec<(Instant, Shown)> {
    let mut shown = Vec::new();
    let patience = Instant::now() + Duration::from_secs(30);
    while !so(link, &shown) {
        link.pump(Duration::from_millis(50)).await;
        shown.extend(link.shown());
        assert!(
            Instant::now() < patience,
            "never: {:?} {} {shown:?}",
            asked_and_lost(),
            link.told()
        );
    }
    shown
}

async fn first_picture(link: &mut impl Link) -> Vec<(Instant, Shown)> {
    until(link, |_, shown| {
        matches!(shown.last(), Some((_, Shown::Clean(_))))
    })
    .await
}

/// Waits for a clean picture and for the estimate of the bandwidth. Then the
/// weather turns bad.
async fn measure(link: &mut impl Link, name: &str) {
    let mut shown = first_picture(link).await;
    link.pump(Duration::from_secs(setting("LOSS_WARM", 8)))
        .await;
    let count = || (SEEN.whole.load(Relaxed), SEEN.asked.load(Relaxed));
    let before = count();
    let sent = link.weather().traffic.lock().unwrap().clone();
    let share = setting("LOSS_PERCENT", 0.0) / 100.0;
    link.weather()
        .turns(at_random(share, setting("LOSS_RUN", 1)));
    let from = Instant::now();
    let length = Duration::from_secs(setting("LOSS_SECONDS", 20));
    while from.elapsed() < length {
        link.pump(Duration::from_millis(500)).await;
    }
    let until = Instant::now();
    let after = count();
    shown.extend(link.shown());
    let traffic = link.weather().traffic.lock().unwrap().clone();
    let sight = sight(&shown, &traffic.lost, from, until);
    let seconds = (until - from).as_secs_f64();
    let rate = |now: (u32, u64), then: (u32, u64)| (now.1 - then.1) as f64 * 0.008 / seconds;
    let share_of = |time: Duration| 100.0 * time.as_secs_f64() / seconds;
    println!(
        "{name} {}%x{} | smeared {:.1}% still {:.1}% longest {:.0} ms | healed {} times p50 {:.0} p95 {:.0} max {:.0} ms | whole {:.0}/min asked {} | fps {:.1} | video {:.0} again {:.0} sound {:.0} kbit/s | lost {} of {} | delay p50 {:.0} p95 {:.0} ms | asked again and given up {:?} | {}",
        setting("LOSS_PERCENT", 0.0),
        setting("LOSS_RUN", 1),
        share_of(sight.smeared),
        share_of(sight.still),
        sight.longest.as_secs_f64() * 1000.0,
        sight.healed.len(),
        part(&sight.healed, 0.5),
        part(&sight.healed, 0.95),
        part(&sight.healed, 1.0),
        f64::from(after.0 - before.0) * 60.0 / seconds,
        after.1 - before.1,
        sight.pictures as f64 / seconds,
        rate(traffic.video, sent.video),
        rate(traffic.again, sent.again),
        rate(traffic.sound, sent.sound),
        traffic.lost.len(),
        traffic.video.0 - sent.video.0,
        part(&sight.delays, 0.5),
        part(&sight.delays, 0.95),
        asked_and_lost(),
        link.told(),
    );
}

/// A connection with 10 ms on each way, and small pictures that are whole only
/// when somebody asks.
fn small(frame_rate: u32) -> (SyntheticSource, Weather, Lossy) {
    SEEN.only_asked.store(true, Relaxed);
    let source = SyntheticSource {
        width: 512,
        height: 288,
        frame_rate,
    };
    let weather = Weather::calm();
    let network = weather.network(Duration::from_millis(10));
    (source, weather, network)
}

fn small_room(codec: VideoCodecId, frame_rate: u32) -> Room {
    let (source, weather, network) = small(frame_rate);
    let encoding = EncoderSettings {
        bitrate_kbps: 500,
        adaptive: false,
    };
    Room::open(codec, source, encoding, weather, network)
}

async fn small_call() -> Call {
    let (source, weather, network) = small(15);
    Call::open(ScreenEncoding::Vp8, source, weather, network).await
}

/// Loses the first copy of every twentieth packet with a picture or with sound.
/// The queues that ask for them again wait longer than usual, for the sake of
/// busy computers.
fn lose_every_twentieth(link: &impl Link) {
    for queue in SEEN.queues.lock().unwrap().iter() {
        if queue.property("do-retransmission") {
            queue.set_property("latency", 2000_u32);
        }
    }
    let mut packets = 0;
    link.weather().turns(move |load| {
        let new = matches!(load, Load::Picture | Load::Sound);
        packets += u32::from(new);
        new && packets % 20 == 0
    });
}

/// How many requests for lost packets the queue of each source sent, and how
/// many packets it gave up.
fn asked_and_lost() -> Vec<(u64, u64)> {
    let queues = SEEN.queues.lock().unwrap();
    let counts = queues.iter().map(|queue| {
        let stats = queue.property::<gst::Structure>("stats");
        let count = |name| stats.get::<u64>(name).unwrap();
        (count("rtx-count"), count("num-lost"))
    });
    let mut counts: Vec<_> = counts.collect();
    counts.sort();
    counts
}

fn all_clean(shown: &[(Instant, Shown)]) -> bool {
    let mut looks = shown.iter().map(|(_, look)| look);
    looks.all(|look| matches!(look, Shown::Clean(_)))
}

/// Waits for a picture, and until no whole one is on its way any more. Returns
/// how many the encoder was asked for by then.
async fn steady(link: &mut impl Link) -> u32 {
    loop {
        let requests = SEEN.asked.load(Relaxed);
        first_picture(link).await;
        link.pump(Duration::from_secs(1)).await;
        if SEEN.asked.load(Relaxed) == requests {
            return requests;
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_lost_packet_is_sent_again_and_nothing_is_missing() {
    if !alone("a_lost_packet_is_sent_again_and_nothing_is_missing") {
        return;
    }
    let mut room = small_room(VideoCodecId::Vp8, 15);
    steady(&mut room).await;
    lose_every_twentieth(&room);
    let repaired = |_: &Room, shown: &[_]| {
        matches!(asked_and_lost()[..], [(10.., 0), (10.., 0)]) && shown.len() > 20
    };
    let mut shown = until(&mut room, repaired).await;
    // Pictures and sound are complete, so nobody reads of a loss. What the
    // viewer reported by now is in the second of the presenter's next numbers.
    let before = room.sender.len();
    let nobody_reads_of_it = |room: &Room, _: &[_]| {
        let presenter = room.sender.last().and_then(|stats| stats.packets_lost);
        let numbers = (presenter, room.stats.packets_lost);
        room.sender.len() > before + 1 && numbers == (Some(0), Some(0))
    };
    shown.extend(until(&mut room, nobody_reads_of_it).await);
    assert!(all_clean(&shown), "{shown:?}");
    room.close();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_call_repairs_its_screen_and_no_sound() {
    if !alone("a_call_repairs_its_screen_and_no_sound") {
        return;
    }
    let mut call = small_call().await;
    steady(&mut call).await;
    lose_every_twentieth(&call);
    let (mut shown, mut offers) = (Vec::new(), Vec::new());
    for requests in [10, 30] {
        // The microphone, the sound of the screen, and its pictures.
        let repaired = |_: &Call, _: &[_]| match asked_and_lost()[..] {
            [(0, 5..), (0, 5..), (asked, 0)] => asked > requests,
            _ => false,
        };
        shown.extend(until(&mut call, repaired).await);
        // Everything that changes in a call makes another offer.
        let offer = call.publisher.offer().await.unwrap();
        call.exchange(&offer).await;
        let mut lines = offer.lines();
        let sources = lines.find(|line| line.starts_with("a=ssrc-group:FID "));
        offers.push((resent(&offer), sources.unwrap().to_owned()));
    }
    // A server keeps to the first numbers and sources of what is sent again.
    assert_eq!(offers[0], offers[1]);
    assert!(all_clean(&shown), "{shown:?}");
    call.close();
}

/// Loses a packet of a picture for good. For a while it also loses everything
/// that the viewer says.
async fn loses_one_for_good(link: &mut impl Link, deaf: Duration) {
    let requests = steady(link).await;
    let hears = Arc::new(AtomicBool::new(deaf.is_zero()));
    let (heard, mut lost) = (hears.clone(), false);
    link.weather().turns(move |load| match load {
        Load::Picture => !std::mem::replace(&mut lost, true),
        Load::Again => true,
        Load::Back => !heard.load(Relaxed),
        Load::Sound | Load::Rest => false,
    });
    link.pump(deaf).await;
    if !hears.swap(true, Relaxed) {
        assert_eq!(SEEN.asked.load(Relaxed), requests, "nobody heard it");
    }
    let mut shown = until(link, |_, _| SEEN.asked.load(Relaxed) > requests).await;
    let answered = Instant::now();
    let followed = until(link, |_, shown| {
        let painted = SEEN.painted.lock().unwrap();
        shown.iter().any(|(_, look)| {
            matches!(look, Shown::Clean(number) if painted[*number as usize] > answered)
        })
    });
    shown.extend(followed.await);
    assert!(all_clean(&shown), "{shown:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_picture_that_cannot_be_repaired_is_never_shown() {
    if !alone("a_picture_that_cannot_be_repaired_is_never_shown") {
        return;
    }
    let mut encoders = clarity_media::video_codec_inventory();
    encoders.retain(|encoder| encoder.available);
    for encoder in encoders {
        let mut room = small_room(encoder.codec, 15);
        let patience = Duration::from_secs(10);
        let first = tokio::time::timeout(patience, first_picture(&mut room)).await;
        // A graphics card refuses when it encodes enough for other programs.
        if first.is_ok() || !encoder.hardware {
            loses_one_for_good(&mut room, Duration::ZERO).await;
        }
        room.close();
    }
    let mut call = small_call().await;
    loses_one_for_good(&mut call, Duration::ZERO).await;
    call.close();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_lost_request_for_a_whole_picture_is_repeated() {
    if !alone("a_lost_request_for_a_whole_picture_is_repeated") {
        return;
    }
    let mut room = small_room(VideoCodecId::Vp8, 15);
    loses_one_for_good(&mut room, Duration::from_millis(800)).await;
    room.close();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_still_screen_is_not_taken_for_lost_packets() {
    if !alone("a_still_screen_is_not_taken_for_lost_packets") {
        return;
    }
    let mut room = small_room(VideoCodecId::Vp8, 2);
    let requests = steady(&mut room).await;
    let shown = until(&mut room, |_, shown| shown.len() > 7).await;
    assert!(all_clean(&shown), "{shown:?}");
    assert_eq!(SEEN.asked.load(Relaxed), requests);
    assert_eq!(asked_and_lost(), [(0, 0), (0, 0)]);
    room.close();
}
