//! The worker of a call, connected to a stand-in for the media server. The
//! sound is made up, and nothing leaves this computer.
use super::*;
use std::sync::LazyLock;
use tokio::{sync::Notify, task::JoinSet};
use tokio_tungstenite::{accept_async, client_async};

#[cfg(windows)]
#[path = "../../../test-support/headless.rs"]
mod headless;

/// The made-up microphone, by the name it is looked for with.
pub(super) static TONE: LazyLock<AudioDevice> =
    LazyLock::new(|| AudioDevice::microphone("tone".into(), "Tone".into()));

/// Long enough for whatever should not happen.
const QUIET: Duration = Duration::from_millis(300);

/// What the media server is told about this person's microphone.
#[derive(Debug, PartialEq, Eq)]
enum Track {
    Offered,
    Muted(bool),
}

/// What a look says about the microphone.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Look {
    Finds,
    Misses,
    Fails,
}
use Look::*;

struct Call {
    person: watch::Sender<audio::Choice>,
    /// The answers to looks. Each look waits for one.
    looks: mpsc::UnboundedSender<Look>,
    port: mpsc::UnboundedSender<VoiceCommand>,
    told: mpsc::UnboundedReceiver<VoiceEvent>,
    server: mpsc::UnboundedReceiver<Track>,
    gate: MicGate,
    /// Lets the server answer the offer of a microphone.
    answer: Arc<Notify>,
    heard: Arc<Notify>,
    tasks: JoinSet<()>,
}

/// A microphone that cannot open.
fn missing() -> VoiceInput {
    VoiceInput::Microphone {
        device: Some(AudioDevice::microphone(
            "clarity-missing-device".into(),
            "Missing".into(),
        )),
        processing: VoiceProcessing::OFF,
    }
}

fn no_ice() -> IceConfiguration {
    IceConfiguration {
        ice_servers: vec![],
        expires_at: String::new(),
    }
}

impl Call {
    /// Connected and muted, with a server that answers offers at once.
    async fn start(tells: bool, choice: audio::Choice) -> Self {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let dial = async {
            let stream = TcpStream::connect(listener.local_addr().unwrap()).await;
            let stream = MaybeTlsStream::Plain(stream.unwrap());
            client_async("ws://stand-in/", stream).await.unwrap().0
        };
        let accept = async { accept_async(listener.accept().await.unwrap().0).await };
        let (mut socket, far) = tokio::join!(dial, accept);

        let (person, choices) = watch::channel(choice);
        let (looks, answers) = mpsc::unbounded_channel::<Look>();
        let answers = Arc::new(tokio::sync::Mutex::new(answers));
        let scan = move || {
            let answers = answers.clone();
            Box::pin(async move {
                let look = answers.lock().await.recv().await?;
                (look != Fails).then(|| VoiceDevices {
                    inputs: (look == Finds).then(|| TONE.clone()).into_iter().collect(),
                    outputs: vec![AudioDevice::speakers("desk".into(), "Desk".into())],
                })
            }) as audio::Scan
        };
        let mut devices = audio::Devices::with(choices, tells, Box::new(scan));

        let mut tasks = JoinSet::new();
        let (tx, mut deliveries) = mpsc::unbounded_channel();
        let gate = MicGate::default();
        let bound = gate.clone();
        tasks.spawn(async move {
            let groups = GroupSession::stand_in(no_ice());
            let events = Events {
                subscriber: Arc::default(),
                admission: Admission::Fresh,
                recovery: Mutex::default(),
                playback: Arc::default(),
                gate: bound,
                tx,
                wake: || {},
            };
            let roster = Roster {
                catalog: Default::default(),
                local: "me".into(),
                peers: Default::default(),
            };
            let lease = events.subscriber.clone().lock_owned().await;
            let output = devices.begin();
            let media = (&mut devices, output, lease);
            let end = drive(
                &mut socket,
                no_ice(),
                media,
                &events,
                roster,
                &groups,
                (
                    false,
                    Signaling::Forwarded {
                        control: None,
                        audience: audience::Audience::default(),
                    },
                ),
            );
            panic!("the call ended: {:?}", end.await);
        });
        let (server, seen) = mpsc::unbounded_channel();
        let (answer, heard) = (Arc::new(Notify::new()), Arc::new(Notify::new()));
        answer.notify_one();
        tasks.spawn(serve(far.unwrap(), server, answer.clone(), heard.clone()));

        let (ready, port) = oneshot::channel();
        let (tell, told) = mpsc::unbounded_channel();
        tasks.spawn(async move {
            let mut ready = Some(ready);
            while let Some(delivery) = deliveries.recv().await {
                match delivery {
                    Delivery::Ready(port, _) => ready.take().unwrap().send(port).unwrap(),
                    Delivery::Event(event) => match *event {
                        VoiceEvent::Audio { .. }
                        | VoiceEvent::Speech { .. }
                        | VoiceEvent::OwnSpeech { .. } => {}
                        event => drop(tell.send(event)),
                    },
                }
            }
        });
        let port = timeout(WAIT, port).await.expect("a connection").unwrap();
        Self {
            person,
            looks,
            port,
            told,
            server: seen,
            gate,
            answer,
            heard,
            tasks,
        }
    }

    fn look(&self, look: Look) {
        self.looks.send(look).unwrap();
    }

    /// An unmute, or a key that is held for as long as the result is kept.
    fn press(&self) -> VoiceRelease {
        let (release, press) = voice_press();
        self.port.send(VoiceCommand::Hold(press)).ok().unwrap();
        release
    }

    /// A press that waits for this look. One that ran before the press could
    /// take the answer, so the press comes well ahead of it.
    async fn press_and_look(&mut self, look: Look) -> VoiceRelease {
        let press = self.press();
        self.nothing_happens().await;
        self.look(look);
        press
    }

    /// The open microphone says itself that it is gone.
    fn unplug(&self) {
        let Binding::Bound(publisher) = &*self.gate.0.lock().unwrap() else {
            panic!("no microphone was opened");
        };
        publisher.upgrade().unwrap().unplug_test_input();
    }

    async fn is_told(&mut self, event: VoiceEvent) {
        let next = timeout(WAIT, self.told.recv()).await;
        assert_eq!(next.expect("an answer"), Some(event));
    }

    async fn server_sees(&mut self, track: Track) {
        let next = timeout(WAIT, self.server.recv()).await;
        assert_eq!(next.expect("a request"), Some(track));
    }

    async fn is_heard(&self) {
        let heard = timeout(WAIT, self.heard.notified()).await;
        heard.expect("the others hear the microphone");
    }

    async fn nothing_happens(&mut self) {
        tokio::time::sleep(QUIET).await;
        assert!(self.told.try_recv().is_err());
        assert!(self.server.try_recv().is_err());
    }

    fn share(&self, source: crate::SourceConfig) {
        let share = VoiceCommand::Share {
            source: Box::new(source),
            motion: false,
            audio: ShareAudio::Off,
            encoding: ScreenEncoding::Vp8,
        };
        self.port.send(share).ok().unwrap();
    }

    fn choose(&self, input: VoiceInput) {
        self.person.send_replace((input, VoiceOutput::Test));
    }

    async fn end(mut self) {
        // Dropping a JoinSet only requests cancellation. Wait for the call and
        // server to drop their pipelines and register teardown workers before
        // the drain can observe an empty registry.
        self.tasks.shutdown().await;
        assert!(self.told.is_closed() && self.server.is_closed());
        drop(self);
        // Media that is still going down must not outlive the program.
        let drained = || clarity_media::drain_teardowns(Duration::from_secs(20));
        assert!(tokio::task::spawn_blocking(drained).await.unwrap());
    }
}

/// One other person who talks, and an ear for the microphone of this call.
async fn serve(
    mut socket: WebSocketStream<TcpStream>,
    seen: mpsc::UnboundedSender<Track>,
    may_answer: Arc<Notify>,
    hears: Arc<Notify>,
) {
    let packet = |message| {
        let response = lk::SignalResponse {
            message: Some(message),
        };
        Message::Binary(response.encode_to_vec().into())
    };
    let candidate = |target, line, value| {
        let Ok(Out::Trickle(candidate)) = trickle(target, line, value, false) else {
            unreachable!()
        };
        packet(In::Trickle(candidate))
    };
    let description = |kind: &str, sdp, id| lk::SessionDescription {
        r#type: kind.into(),
        sdp,
        id,
        ..Default::default()
    };
    let (friend, mut from_friend) = VoicePublisher::new(&no_ice(), VoiceInput::TEST).unwrap();
    let (ear, mut from_ear) = VoiceReceiver::new(&no_ice(), VoiceOutput::Test).unwrap();
    let offer = description("offer", friend.offer().await.unwrap(), 1);
    socket.send(packet(In::Offer(offer))).await.unwrap();
    loop {
        let message = tokio::select! {
            event = from_friend.recv() => {
                if let Some(VoiceTxEvent::Candidate { line, value }) = event {
                    let next = candidate(SignalTarget::Subscriber, line, value);
                    socket.send(next).await.unwrap();
                }
                continue;
            }
            event = from_ear.recv() => {
                match event {
                    Some(VoiceRxEvent::Candidate { line, value }) => {
                        let next = candidate(SignalTarget::Publisher, line, value);
                        socket.send(next).await.unwrap();
                    }
                    Some(VoiceRxEvent::Audio { .. }) => hears.notify_waiters(),
                    _ => {}
                }
                continue;
            }
            message = socket.next() => match message {
                Some(Ok(Message::Binary(data))) => lk::SignalRequest::decode(data).unwrap(),
                Some(Ok(_)) => continue,
                _ => return,
            },
        };
        match message.message.unwrap() {
            Out::Answer(answer) => friend.answer(&answer.sdp).await.unwrap(),
            Out::Trickle(next) => {
                let init: serde_json::Value = serde_json::from_str(&next.candidate_init).unwrap();
                let line = init["sdpMLineIndex"].as_u64().unwrap() as u32;
                let value = init["candidate"].as_str().unwrap();
                match SignalTarget::try_from(next.target).unwrap() {
                    SignalTarget::Subscriber => friend.candidate(line, value),
                    SignalTarget::Publisher => ear.candidate(line, value),
                }
            }
            Out::AddTrack(track) => {
                let info = lk::TrackInfo {
                    sid: "track".into(),
                    ..Default::default()
                };
                let published = In::TrackPublished(lk::TrackPublishedResponse {
                    cid: track.cid,
                    track: Some(info),
                });
                socket.send(packet(published)).await.unwrap();
            }
            Out::Offer(offer) => {
                let _ = seen.send(Track::Offered);
                may_answer.notified().await;
                let sdp = ear.answer(&offer.sdp).await.unwrap();
                let answer = In::Answer(description("answer", sdp, offer.id));
                socket.send(packet(answer)).await.unwrap();
            }
            Out::Mute(request) => drop(seen.send(Track::Muted(request.muted))),
            Out::PingReq(ping) => {
                let pong = In::PongResp(lk::Pong {
                    last_ping_timestamp: ping.timestamp,
                    timestamp: 0,
                });
                socket.send(packet(pong)).await.unwrap();
            }
            _ => {}
        }
    }
}

/// Where the system moves sound to another device without a word.
const LOOKS: bool = false;
/// Where devices say themselves that they are gone.
const TELLS: bool = true;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_lost_microphone_is_told_once_and_only_a_new_press_opens_it_again() {
    let mut call = Call::start(LOOKS, (VoiceInput::TEST, VoiceOutput::Test)).await;
    let first = call.press();
    call.look(Finds);
    call.is_told(VoiceEvent::Publishing).await;
    call.server_sees(Track::Offered).await;
    call.is_heard().await;
    call.look(Misses);
    call.is_told(VoiceEvent::InputFailed).await;
    call.server_sees(Track::Muted(true)).await;
    // While it is gone, another one could take its place. A press opens none.
    let second = call.press_and_look(Misses).await;
    call.is_told(VoiceEvent::InputFailed).await;
    // It is back, and both presses are still held.
    call.look(Finds);
    call.nothing_happens().await;
    let third = call.press();
    call.is_told(VoiceEvent::Publishing).await;
    call.server_sees(Track::Muted(false)).await;
    call.is_heard().await;
    // The presses before it have nothing to say any more.
    drop((first, second));
    call.nothing_happens().await;
    drop(third);
    call.is_told(VoiceEvent::Muted).await;
    call.server_sees(Track::Muted(true)).await;
    call.end().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_microphone_is_found_before_it_opens_where_the_system_would_not_say() {
    let mut call = Call::start(LOOKS, (VoiceInput::TEST, VoiceOutput::Test)).await;
    let first = call.press();
    call.nothing_happens().await;
    // Whoever lets go does not wait for the look, which goes on alone.
    drop(first);
    call.is_told(VoiceEvent::Muted).await;
    call.look(Misses);
    call.nothing_happens().await;
    for look in [Misses, Fails, Finds] {
        let press = call.press_and_look(look).await;
        if look == Finds {
            call.is_told(VoiceEvent::Publishing).await;
            call.server_sees(Track::Offered).await;
            call.is_heard().await;
        } else {
            call.is_told(VoiceEvent::InputFailed).await;
        }
        drop(press);
    }
    call.is_told(VoiceEvent::Muted).await;
    call.server_sees(Track::Muted(true)).await;
    call.end().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_screen_can_be_shared_without_a_microphone() {
    let mut call = Call::start(LOOKS, (VoiceInput::TEST, VoiceOutput::Test)).await;
    // Nobody answers a look here, so this would wait for one.
    call.share(crate::SourceConfig::Idle);
    call.is_told(VoiceEvent::Sharing(ShareStatus::Starting))
        .await;
    call.server_sees(Track::Offered).await;
    call.end().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn nobody_is_heard_through_the_microphone_before_a_choice() {
    // A choice and a press that come together are taken in any order.
    for _ in 0..4 {
        let mut call = Call::start(TELLS, (VoiceInput::TEST, VoiceOutput::Test)).await;
        call.choose(missing());
        let first = call.press();
        call.is_told(VoiceEvent::InputFailed).await;
        call.nothing_happens().await;
        call.choose(VoiceInput::TEST);
        let second = call.press();
        call.is_told(VoiceEvent::Publishing).await;
        call.server_sees(Track::Offered).await;
        drop((first, second));
        call.is_told(VoiceEvent::Muted).await;
        call.server_sees(Track::Muted(true)).await;
        // With a sender that is silent.
        call.choose(missing());
        let _third = call.press();
        call.is_told(VoiceEvent::InputFailed).await;
        call.nothing_happens().await;
        call.end().await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn another_choice_during_the_first_unmute_is_found_before_it_is_heard() {
    let cleaned = VoiceInput::Test(VoiceProcessing {
        automatic_gain: true,
        ..VoiceProcessing::OFF
    });
    for (look, again) in [Finds, Misses, Fails]
        .into_iter()
        .flat_map(|look| [(look, false), (look, true)])
    {
        let mut call = Call::start(LOOKS, (VoiceInput::TEST, VoiceOutput::Test)).await;
        // The server takes its time.
        call.answer.notified().await;
        let mut press = call.press();
        call.look(Finds);
        call.server_sees(Track::Offered).await;
        if again {
            // The next one waits until this one is done.
            drop(press);
            call.nothing_happens().await;
            press = call.press();
        }
        call.choose(cleaned.clone());
        call.nothing_happens().await;
        call.answer.notify_one();
        call.nothing_happens().await;
        call.look(look);
        if again || look != Finds {
            call.server_sees(Track::Muted(true)).await;
        }
        if look == Finds {
            call.is_told(VoiceEvent::Publishing).await;
            if again {
                call.server_sees(Track::Muted(false)).await;
            }
            call.is_heard().await;
        } else {
            call.is_told(VoiceEvent::InputFailed).await;
        }
        call.nothing_happens().await;
        drop(press);
        call.end().await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_microphone_that_says_it_is_gone_is_told_once_and_can_be_tried_again() {
    let mut call = Call::start(TELLS, (VoiceInput::TEST, VoiceOutput::Test)).await;
    let first = call.press();
    call.is_told(VoiceEvent::Publishing).await;
    call.server_sees(Track::Offered).await;
    call.unplug();
    call.is_told(VoiceEvent::InputFailed).await;
    call.server_sees(Track::Muted(true)).await;
    call.port.send(VoiceCommand::Mute).ok().unwrap();
    call.nothing_happens().await;
    drop(first);
    let _second = call.press();
    call.is_told(VoiceEvent::Publishing).await;
    call.server_sees(Track::Muted(false)).await;
    call.is_heard().await;
    call.end().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_first_unmute_that_ends_early_gets_one_answer_when_its_track_is_ready() {
    for (tells, lost) in [(LOOKS, true), (TELLS, true), (TELLS, false)] {
        let mut call = Call::start(tells, (VoiceInput::TEST, VoiceOutput::Test)).await;
        // The server takes its time.
        call.answer.notified().await;
        let _first = call.press();
        call.look(Finds);
        call.server_sees(Track::Offered).await;
        match (lost, tells) {
            (true, LOOKS) => call.look(Misses),
            (true, TELLS) => call.unplug(),
            (false, _) => call.port.send(VoiceCommand::Mute).ok().unwrap(),
        }
        call.nothing_happens().await;
        call.answer.notify_one();
        let answer = match lost {
            true => VoiceEvent::InputFailed,
            false => VoiceEvent::Muted,
        };
        call.is_told(answer).await;
        call.server_sees(Track::Muted(true)).await;
        call.nothing_happens().await;
        // Nothing of it is left to answer the next one.
        call.look(Finds);
        call.nothing_happens().await;
        let _next = call.press();
        call.is_told(VoiceEvent::Publishing).await;
        call.server_sees(Track::Muted(false)).await;
        call.nothing_happens().await;
        call.end().await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_chosen_microphone_that_refuses_closes_and_the_next_choice_opens_nothing() {
    let mut call = Call::start(TELLS, (VoiceInput::TEST, VoiceOutput::Test)).await;
    let _first = call.press();
    call.is_told(VoiceEvent::Publishing).await;
    call.server_sees(Track::Offered).await;
    call.choose(missing());
    call.is_told(VoiceEvent::InputFailed).await;
    call.server_sees(Track::Muted(true)).await;
    call.choose(VoiceInput::TEST);
    call.nothing_happens().await;
    let _second = call.press();
    call.is_told(VoiceEvent::Publishing).await;
    call.server_sees(Track::Muted(false)).await;
    call.is_heard().await;
    // Another one that works goes on without a word.
    call.choose(VoiceInput::Test(VoiceProcessing::available()));
    call.nothing_happens().await;
    call.is_heard().await;
    call.end().await;
}

/// Only Windows goes on with speakers that are not there, and says so.
#[cfg(windows)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn speakers_that_are_gone_are_told_once_and_others_play_when_chosen() {
    // The test publisher binds to loopback. A named output, unlike Test,
    // needs the same binding explicitly even when the device is missing.
    if headless::ran_in_child(
        "voice::worker_test::speakers_that_are_gone_are_told_once_and_others_play_when_chosen",
        &[("CLARITY_LOCAL_MEDIA", "1")],
    ) {
        return;
    }
    let missing = AudioDevice::speakers("clarity-missing-device".into(), "Missing".into());
    let missing = VoiceOutput::Speakers(Some(missing));
    let mut call = Call::start(TELLS, (VoiceInput::TEST, missing.clone())).await;
    call.is_told(VoiceEvent::SpeakersGone).await;
    // A look without them changes nothing.
    call.look(Finds);
    call.nothing_happens().await;
    for _ in 0..2 {
        let other = (VoiceInput::TEST, VoiceOutput::Test);
        call.person.send_replace(other);
        call.is_told(VoiceEvent::SpeakersBack).await;
        call.person
            .send_replace((VoiceInput::TEST, missing.clone()));
        call.is_told(VoiceEvent::SpeakersGone).await;
    }
    call.end().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn speaking_does_not_wait_for_a_screen_that_starts() {
    let mut call = Call::start(TELLS, (VoiceInput::TEST, VoiceOutput::Test)).await;
    // The server takes its time.
    call.answer.notified().await;
    call.share(crate::SourceConfig::Synthetic(crate::SyntheticSource {
        width: 320,
        height: 180,
        frame_rate: 15,
    }));
    let starting = || VoiceEvent::Sharing(ShareStatus::Starting);
    call.is_told(starting()).await;
    call.server_sees(Track::Offered).await;
    // Nothing can be sent yet. A press waits for that, and gets one answer.
    let first = call.press();
    call.nothing_happens().await;
    call.answer.notify_one();
    call.is_told(VoiceEvent::Publishing).await;
    call.server_sees(Track::Muted(true)).await;
    call.server_sees(Track::Muted(false)).await;
    // It opens, and from here on it has nothing to do with the microphone.
    for _ in ["opens", "is offered"] {
        call.is_told(starting()).await;
    }
    call.server_sees(Track::Offered).await;
    drop(first);
    call.is_told(VoiceEvent::Muted).await;
    let _second = call.press();
    call.is_told(VoiceEvent::Publishing).await;
    call.nothing_happens().await;
    call.answer.notify_one();
    let live = VoiceEvent::Sharing(ShareStatus::Live(crate::VideoCodecId::Vp8));
    call.is_told(live).await;
    call.is_heard().await;
    call.end().await;
}
