//! The sound devices of a call. They can change while it goes on, and outlive a
//! reconnection. A device that somebody chose is never swapped for another one:
//! others might be heard by the people in the room, or hear them.
use super::*;
use std::pin::Pin;
use tokio::sync::watch;

pub(super) type Choice = (VoiceInput, VoiceOutput);

/// Windows says when a device is gone. Elsewhere the sound server moves the
/// sound to another one without a word, and opening speakers that are not
/// there ends the call. Devices chosen by name are looked for there instead,
/// before they are opened and all through the call.
const TELLS: bool = cfg!(windows);
const INTERVAL: Duration = Duration::from_secs(2);
/// On Windows the first look of a program takes several seconds.
const LIMIT: Duration = Duration::from_secs(if TELLS { 15 } else { 3 });
/// A busy computer can miss a look or two in a row. After more of them nobody
/// can say where the sound goes, so the devices count as gone.
const MISSES: u32 = 3;
/// Speakers that still refuse do so at once.
const SETTLE: Duration = Duration::from_secs(1);

/// Where the sound of a call goes.
///
/// - Playing: to the chosen speakers.
/// - Looking: nowhere yet. They have to be found before they can be opened.
/// - Gone: nowhere, and the person knows. Looks go on until they are there.
/// - Trying: to the chosen speakers again. The person hears that they are back
///   once they have lasted until then.
///
/// Another choice or connection, a look, a loss the speakers report and the end
/// of Trying move it. A look that failed says nothing about speakers that play,
/// but nothing is played to ones it did not find. No state is terminal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Route {
    Playing,
    Looking,
    Gone,
    Trying(Instant),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Found {
    Present,
    Missing,
    Unknown,
}

impl Route {
    fn chosen(self, look_first: bool, now: Instant) -> Self {
        match (self.told(), look_first) {
            (false, false) => Self::Playing,
            (false, true) => Self::Looking,
            (true, false) => Self::Trying(now + SETTLE),
            (true, true) => Self::Gone,
        }
    }

    fn looked(self, found: Found, now: Instant) -> Self {
        match (self, found) {
            (Self::Looking, Found::Present) => Self::Playing,
            (Self::Gone, Found::Present) => Self::Trying(now + SETTLE),
            (Self::Looking, _) | (_, Found::Missing) => Self::Gone,
            (state, _) => state,
        }
    }

    fn lost(self) -> Self {
        match self {
            Self::Playing | Self::Trying(_) => Self::Gone,
            silent => silent,
        }
    }

    fn settled(self, now: Instant) -> Self {
        match self {
            Self::Trying(until) if now >= until => Self::Playing,
            state => state,
        }
    }

    fn audible(self) -> bool {
        matches!(self, Self::Playing | Self::Trying(_))
    }

    /// The person has read that the speakers are gone.
    fn told(self) -> bool {
        matches!(self, Self::Gone | Self::Trying(_))
    }
}

pub(super) type Scan = Pin<Box<dyn Future<Output = Option<VoiceDevices>> + Send>>;
pub(super) type Scanner = Box<dyn Fn() -> Scan + Send + Sync>;

/// One look at a time, and the next one a while after it. Another choice or
/// connection drops a look that runs, because it can be older than that.
enum Look {
    At(Instant),
    Running(Scan),
}

/// None if it failed or took too long.
async fn scan() -> Option<VoiceDevices> {
    // A blocking driver call may outlive cancellation. Keep the permit on
    // the blocking thread so repeated joins cannot pile up stuck workers.
    static SCAN: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(1);
    timeout(LIMIT, async {
        let permit = SCAN.acquire().await.ok()?;
        let scan = tokio::task::spawn_blocking(move || {
            let _permit = permit;
            VoiceDevices::discover().ok()
        });
        scan.await.ok().flatten()
    })
    .await
    .ok()
    .flatten()
}

fn microphone(input: &VoiceInput) -> Option<&AudioDevice> {
    match input {
        VoiceInput::Microphone { device, .. } => device.as_ref(),
        #[cfg(not(test))]
        VoiceInput::Test(_) => None,
        // The tests of a whole call unplug it.
        #[cfg(test)]
        VoiceInput::Test(_) => Some(&worker_test::TONE),
    }
}

fn speakers(output: &VoiceOutput) -> Option<&AudioDevice> {
    match output {
        VoiceOutput::Speakers(device) => device.as_ref(),
        VoiceOutput::Silent | VoiceOutput::Test => None,
    }
}

/// Whether this very device is there. Without a name any one will do.
fn find<T: Eq>(name: Option<&T>, devices: &[T]) -> Found {
    let present = match name {
        Some(device) => devices.contains(device),
        None => !devices.is_empty(),
    };
    if present {
        Found::Present
    } else {
        Found::Missing
    }
}

pub(super) enum Event {
    /// The person wants other devices or other processing.
    Chosen,
    /// None if the look failed.
    Looked(Option<VoiceDevices>),
    /// Speakers that were opened again have lasted.
    Settled,
}

/// What an event means for the microphone.
#[derive(PartialEq, Eq)]
pub(super) enum Microphone {
    Use(VoiceInput),
    Gone,
}

pub(super) struct Devices {
    choices: watch::Receiver<Choice>,
    used: Choice,
    speakers: Route,
    /// What the last look that worked said about the microphone. Unknown again
    /// after another choice or connection.
    microphone: Found,
    look: Look,
    misses: u32,
    scan: Scanner,
    tells: bool,
}

impl Devices {
    pub(super) fn new(choices: watch::Receiver<Choice>) -> Self {
        Self::with(choices, TELLS, Box::new(|| Box::pin(scan())))
    }

    pub(super) fn with(mut choices: watch::Receiver<Choice>, tells: bool, scan: Scanner) -> Self {
        let used = choices.borrow_and_update().clone();
        let mut devices = Self {
            choices,
            used,
            speakers: Route::Playing,
            microphone: Found::Unknown,
            look: Look::At(Instant::now()),
            misses: 0,
            scan,
            tells,
        };
        devices.speakers = Route::Playing.chosen(devices.look_first(), Instant::now());
        devices
    }

    pub(super) fn input(&self) -> VoiceInput {
        self.used.0.clone()
    }

    /// What a new connection plays through, by the newest choice. Nobody looked
    /// while there was none, so what was seen before no longer counts.
    pub(super) fn begin(&mut self) -> VoiceOutput {
        self.choose();
        self.microphone = Found::Unknown;
        if self.speakers.audible() {
            self.speakers = self.speakers.chosen(self.look_first(), Instant::now());
        }
        if self.speakers.audible() {
            self.used.1.clone()
        } else {
            VoiceOutput::Silent
        }
    }

    /// The person chose something that nothing follows yet.
    pub(super) fn choice_waits(&self) -> bool {
        self.choices.has_changed().unwrap_or(false)
    }

    /// Whether the microphone may open. One without a name may, and any where
    /// the system says when it is gone. Others have to be seen first, because
    /// the system could open another one in their place. That can be a while
    /// ago, so the next look follows at once.
    pub(super) fn microphone_there(&mut self) -> bool {
        self.look_soon();
        self.tells || self.microphone == Found::Present || microphone(&self.used.0).is_none()
    }

    fn look_soon(&mut self) {
        if let Look::At(at) = &mut self.look {
            *at = Instant::now();
        }
    }

    /// Look now, for somebody who waits for the microphone. A dropped wait
    /// loses nothing.
    pub(super) async fn look(&mut self) -> Event {
        self.look_soon();
        Event::Looked(again(&mut self.look, &self.scan).await)
    }

    fn look_first(&self) -> bool {
        !self.tells && speakers(&self.used.1).is_some()
    }

    /// Returns whether the microphone and the speakers changed.
    fn choose(&mut self) -> (bool, bool) {
        let next = self.choices.borrow_and_update().clone();
        let before = std::mem::replace(&mut self.used, next);
        let changed = (before.0 != self.used.0, before.1 != self.used.1);
        self.look = Look::At(Instant::now());
        self.misses = 0;
        if changed.0 {
            self.microphone = Found::Unknown;
        }
        if changed.1 {
            self.speakers = self.speakers.chosen(self.look_first(), Instant::now());
        }
        changed
    }

    /// The next thing to act on. A dropped wait loses nothing.
    pub(super) async fn next(&mut self) -> Event {
        let named = microphone(&self.used.0).is_some() || speakers(&self.used.1).is_some();
        let look = !self.speakers.audible() || !self.tells && named;
        let speakers = self.speakers;
        let settled = async {
            match speakers {
                Route::Trying(until) => tokio::time::sleep_until(until).await,
                _ => std::future::pending().await,
            }
        };
        let choices = &mut self.choices;
        let chosen = async {
            // The other half goes away only together with this call.
            if choices.changed().await.is_err() {
                std::future::pending::<()>().await;
            }
        };
        tokio::select! {
            biased;
            () = chosen => Event::Chosen,
            () = settled => Event::Settled,
            devices = again(&mut self.look, &self.scan), if look => Event::Looked(devices),
        }
    }

    /// Returns what the microphone has to do and what to say about the
    /// speakers, which it opens as needed.
    pub(super) fn apply(
        &mut self,
        event: Event,
        open: impl FnMut(&VoiceOutput) -> bool,
    ) -> (Option<Microphone>, Option<VoiceEvent>) {
        let now = Instant::now();
        let before = self.speakers;
        let mut others = false;
        let mut mic = None;
        match event {
            Event::Chosen => {
                let (input, output) = self.choose();
                mic = input.then(|| Microphone::Use(self.input()));
                others = output;
            }
            Event::Settled => self.speakers = before.settled(now),
            Event::Looked(devices) => {
                let (input, output) = self.judge(devices);
                self.speakers = before.looked(output, now);
                if input != Found::Unknown {
                    self.microphone = input;
                }
                mic = (input == Found::Missing).then_some(Microphone::Gone);
            }
        }
        (mic, self.follow(before, others, open))
    }

    /// Whether a look found the microphone and the speakers. A microphone
    /// without a name, and one that says so itself, are never missed here.
    fn judge(&mut self, devices: Option<VoiceDevices>) -> (Found, Found) {
        let mic = microphone(&self.used.0).filter(|_| !self.tells);
        let Some(devices) = devices else {
            self.misses += 1;
            return match self.misses {
                MISSES.. if mic.is_some() => (Found::Missing, Found::Missing),
                MISSES.. => (Found::Unknown, Found::Missing),
                _ => (Found::Unknown, Found::Unknown),
            };
        };
        self.misses = 0;
        let input = mic.map_or(Found::Present, |mic| find(Some(mic), &devices.inputs));
        (input, find(speakers(&self.used.1), &devices.outputs))
    }

    /// The speakers in use failed or were unplugged.
    pub(super) fn lost(&mut self, open: impl FnMut(&VoiceOutput) -> bool) -> Option<VoiceEvent> {
        let before = self.speakers;
        self.speakers = before.lost();
        self.follow(before, false, open)
    }

    fn follow(
        &mut self,
        before: Route,
        others: bool,
        mut open: impl FnMut(&VoiceOutput) -> bool,
    ) -> Option<VoiceEvent> {
        if self.speakers.audible() && (others || !before.audible()) && !open(&self.used.1) {
            self.speakers = self.speakers.lost();
            open(&VoiceOutput::Silent);
        } else if !self.speakers.audible() && before.audible() {
            open(&VoiceOutput::Silent);
        }
        match (before.told(), self.speakers.told()) {
            (false, true) => Some(VoiceEvent::SpeakersGone),
            (true, false) => Some(VoiceEvent::SpeakersBack),
            _ => None,
        }
    }
}

async fn again(look: &mut Look, scan: &Scanner) -> Option<VoiceDevices> {
    if let Look::At(at) = look {
        tokio::time::sleep_until(*at).await;
        *look = Look::Running(scan());
    }
    let Look::Running(running) = look else {
        return None;
    };
    let devices = running.await;
    *look = Look::At(Instant::now() + INTERVAL);
    devices
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};

    #[test]
    fn silent_speakers_are_named_once_and_open_only_when_found() {
        use Found::*;
        use Route::*;
        let now = Instant::now();
        let until = now + SETTLE;
        // Another choice keeps what the person has read.
        for (before, plain, looked_for) in [
            (Playing, Playing, Looking),
            (Looking, Playing, Looking),
            (Gone, Trying(until), Gone),
            (Trying(now), Trying(until), Gone),
        ] {
            assert_eq!(before.chosen(false, now), plain);
            assert_eq!(before.chosen(true, now), looked_for);
        }
        for (before, present, missing, unknown) in [
            (Playing, Playing, Gone, Playing),
            (Looking, Playing, Gone, Gone),
            (Gone, Trying(until), Gone, Gone),
            (Trying(until), Trying(until), Gone, Trying(until)),
        ] {
            assert_eq!(before.looked(Present, now), present);
            assert_eq!(before.looked(Missing, now), missing);
            assert_eq!(before.looked(Unknown, now), unknown);
        }
        for (before, after) in [
            (Playing, Gone),
            (Looking, Looking),
            (Gone, Gone),
            (Trying(until), Gone),
        ] {
            assert_eq!(before.lost(), after);
        }
        assert_eq!(Trying(until).settled(now), Trying(until));
        assert_eq!(Trying(until).settled(until), Playing);
        for other in [Playing, Looking, Gone] {
            assert_eq!(other.settled(until), other);
        }
    }

    #[test]
    fn voice_device_never_falls_back_to_another_endpoint() {
        assert_eq!(find(Some(&1), &[2, 1]), Found::Present);
        assert_eq!(find(Some(&1), &[2]), Found::Missing);
        assert_eq!(find(Some(&1), &[]), Found::Missing);
        assert_eq!(find(None, &[2]), Found::Present);
        assert_eq!(find::<i32>(None, &[]), Found::Missing);
    }

    /// Named devices that are connected, or None while looks fail.
    type Connected = Arc<Mutex<Option<Vec<&'static str>>>>;

    struct Lab {
        devices: Devices,
        person: watch::Sender<Choice>,
        connected: Connected,
        looks: Arc<AtomicU32>,
        /// Everything that was opened, and the word for it.
        log: Vec<String>,
        broken: bool,
    }

    fn mic(name: &str) -> VoiceInput {
        VoiceInput::Microphone {
            device: Some(AudioDevice::microphone(name.into(), name.into())),
            processing: VoiceProcessing::OFF,
        }
    }

    /// No name, and some processing.
    fn cleaned() -> VoiceInput {
        VoiceInput::Microphone {
            device: None,
            processing: VoiceProcessing {
                automatic_gain: true,
                ..VoiceProcessing::OFF
            },
        }
    }

    fn to(name: &str) -> VoiceOutput {
        VoiceOutput::Speakers(Some(AudioDevice::speakers(name.into(), name.into())))
    }

    impl Lab {
        fn new(tells: bool, choice: Choice, connected: &[&'static str]) -> Self {
            let (person, choices) = watch::channel(choice);
            let connected = Connected::new(Mutex::new(Some(connected.to_vec())));
            let looks = Arc::new(AtomicU32::new(0));
            let (list, count) = (connected.clone(), looks.clone());
            let scan = move || {
                count.fetch_add(1, Ordering::Relaxed);
                let names = list.lock().unwrap().clone();
                let devices = names.map(|names| VoiceDevices {
                    inputs: names.iter().map(|n| device(n, true)).collect(),
                    outputs: names.iter().map(|n| device(n, false)).collect(),
                });
                Box::pin(async move {
                    tokio::time::sleep(Duration::from_millis(100)).await;
                    devices
                }) as Scan
            };
            Self {
                devices: Devices::with(choices, tells, Box::new(scan)),
                person,
                connected,
                looks,
                log: vec![],
                broken: false,
            }
        }

        fn connect(&self, names: Option<&[&'static str]>) {
            *self.connected.lock().unwrap() = names.map(<[_]>::to_vec);
        }

        fn say(&mut self, event: Option<VoiceEvent>) {
            self.log.extend(event.map(|event| format!("{event:?}")));
        }

        fn lose(&mut self) {
            let (log, broken) = (&mut self.log, self.broken);
            let said = self.devices.lost(|output| opened(log, broken, output));
            self.say(said);
        }

        /// Act on whatever comes within a minute. Returns when it came.
        async fn step(&mut self) -> Option<(Duration, Option<Microphone>)> {
            let start = Instant::now();
            let next = self.devices.next();
            let event = timeout(Duration::from_secs(60), next).await.ok()?;
            let (log, broken) = (&mut self.log, self.broken);
            let (mic, said) = self
                .devices
                .apply(event, |output| opened(log, broken, output));
            self.say(said);
            Some((start.elapsed(), mic))
        }

        fn log(&mut self) -> Vec<String> {
            std::mem::take(&mut self.log)
        }
    }

    fn device(name: &str, input: bool) -> AudioDevice {
        if input {
            AudioDevice::microphone(name.into(), name.into())
        } else {
            AudioDevice::speakers(name.into(), name.into())
        }
    }

    fn opened(log: &mut Vec<String>, broken: bool, output: &VoiceOutput) -> bool {
        let name = match output {
            VoiceOutput::Speakers(Some(device)) => device.name(),
            VoiceOutput::Speakers(None) => "default",
            VoiceOutput::Silent => "silence",
            VoiceOutput::Test => "test",
        };
        log.push(name.into());
        !(broken && matches!(output, VoiceOutput::Speakers(_)))
    }

    const MS: fn(u64) -> Duration = Duration::from_millis;

    #[tokio::test(start_paused = true)]
    async fn lost_speakers_fall_silent_and_play_again_when_they_are_back() {
        let mut lab = Lab::new(true, (VoiceInput::DEFAULT, to("headset")), &["screen"]);
        assert!(lab.devices.begin() == to("headset"));
        // Nothing to look for while they play.
        assert!(lab.step().await.is_none());
        lab.lose();
        assert_eq!(lab.log(), ["silence", "SpeakersGone"]);
        assert!(lab.devices.begin() == VoiceOutput::Silent);
        assert_eq!(lab.step().await.unwrap().0, MS(100));
        assert_eq!(lab.step().await.unwrap().0, MS(2100));
        assert_eq!(lab.log(), [""; 0], "other speakers never take their place");
        lab.connect(Some(&["screen", "headset"]));
        assert_eq!(lab.step().await.unwrap().0, MS(2100));
        assert_eq!(lab.log(), ["headset"]);
        assert_eq!(lab.step().await.unwrap().0, SETTLE);
        assert_eq!(lab.log(), ["SpeakersBack"]);
        assert!(lab.step().await.is_none());
        assert_eq!(lab.looks.load(Ordering::Relaxed), 3);
    }

    #[tokio::test(start_paused = true)]
    async fn speakers_that_keep_refusing_are_announced_once() {
        let mut lab = Lab::new(true, (VoiceInput::DEFAULT, to("headset")), &["headset"]);
        lab.lose();
        assert_eq!(lab.log(), ["silence", "SpeakersGone"]);
        for _ in 0..3 {
            lab.step().await.unwrap();
            assert_eq!(lab.log(), ["headset"]);
            lab.lose();
            assert_eq!(lab.log(), ["silence"]);
        }
        lab.broken = true;
        lab.step().await.unwrap();
        assert_eq!(lab.log(), ["headset", "silence"]);
    }

    #[tokio::test(start_paused = true)]
    async fn another_choice_takes_over_from_lost_speakers() {
        let choice = (VoiceInput::DEFAULT, to("headset"));
        let mut lab = Lab::new(true, choice, &[]);
        lab.lose();
        lab.log();
        let other = (VoiceInput::DEFAULT, VoiceOutput::Speakers(None));
        lab.person.send_replace(other);
        let (after, mic) = lab.step().await.unwrap();
        assert!(after.is_zero() && mic.is_none());
        assert_eq!(lab.log(), ["default"]);
        lab.step().await.unwrap();
        assert_eq!(lab.log(), ["SpeakersBack"]);
        // The system has none at all.
        lab.lose();
        assert_eq!(lab.log(), ["silence", "SpeakersGone"]);
        lab.step().await.unwrap();
        assert_eq!(lab.log(), [""; 0]);
        lab.connect(Some(&["screen"]));
        lab.step().await.unwrap();
        assert_eq!(lab.log(), ["default"]);
    }

    #[tokio::test(start_paused = true)]
    async fn a_choice_during_a_reconnection_counts_for_the_next_connection() {
        let mut lab = Lab::new(true, (mic("desk"), to("headset")), &[]);
        assert!(lab.devices.begin() == to("headset"));
        lab.person.send_replace((mic("camera"), to("screen")));
        assert!(lab.devices.begin() == to("screen"));
        assert!(lab.devices.input() == mic("camera"));
        assert!(lab.step().await.is_none(), "and it is acted on once");
    }

    #[tokio::test(start_paused = true)]
    async fn another_microphone_or_processing_reaches_the_sender_without_touching_the_speakers() {
        let mut lab = Lab::new(true, (mic("desk"), to("headset")), &[]);
        let cleaned = VoiceInput::Microphone {
            device: Some(device("camera", true)),
            processing: VoiceProcessing {
                noise_suppression: true,
                ..VoiceProcessing::OFF
            },
        };
        for next in [mic("camera"), cleaned] {
            lab.person.send_replace((next.clone(), to("headset")));
            let (_, heard) = lab.step().await.unwrap();
            assert!(heard == Some(Microphone::Use(next)));
        }
        assert_eq!(lab.log(), [""; 0]);
    }

    #[tokio::test(start_paused = true)]
    async fn a_system_that_moves_sound_silently_is_asked_first_and_again() {
        let mut lab = Lab::new(false, (mic("desk"), to("headset")), &["desk", "headset"]);
        assert!(lab.devices.begin() == VoiceOutput::Silent);
        lab.step().await.unwrap();
        assert_eq!(lab.log(), ["headset"], "without a word");
        assert_eq!(lab.step().await.unwrap().0, MS(2100));
        // One failed look says nothing, and a good one starts over.
        for _ in 0..2 {
            lab.connect(None);
            for _ in 1..MISSES {
                assert!(lab.step().await.unwrap().1.is_none());
            }
            lab.connect(Some(&["desk", "headset"]));
            assert!(lab.step().await.unwrap().1.is_none());
        }
        assert_eq!(lab.log(), [""; 0]);
        lab.connect(Some(&["headset"]));
        let (_, heard) = lab.step().await.unwrap();
        assert!(heard == Some(Microphone::Gone));
        assert_eq!(lab.log(), [""; 0]);
        lab.connect(Some(&["desk"]));
        assert!(lab.step().await.unwrap().1.is_none());
        assert_eq!(lab.log(), ["silence", "SpeakersGone"]);
        lab.connect(None);
        for miss in 1..=MISSES {
            let (_, heard) = lab.step().await.unwrap();
            assert_eq!(heard.is_some(), miss == MISSES);
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_new_connection_looks_for_the_speakers_before_it_opens_them() {
        let choice = (VoiceInput::DEFAULT, to("headset"));
        let mut lab = Lab::new(false, choice, &["headset"]);
        for _ in 0..2 {
            assert!(lab.devices.begin() == VoiceOutput::Silent);
            assert_eq!(lab.step().await.unwrap().0, MS(100));
            assert_eq!(lab.log(), ["headset"], "without a word");
        }
        // The dock goes, and the network and the headset with it.
        lab.connect(Some(&["screen"]));
        assert!(lab.devices.begin() == VoiceOutput::Silent);
        assert_eq!(lab.step().await.unwrap().0, MS(100));
        assert_eq!(lab.log(), ["SpeakersGone"]);
        assert!(lab.devices.begin() == VoiceOutput::Silent);
        lab.connect(Some(&["headset"]));
        lab.step().await.unwrap();
        lab.step().await.unwrap();
        assert_eq!(lab.log(), ["headset", "SpeakersBack"]);
    }

    #[tokio::test(start_paused = true)]
    async fn what_was_seen_before_a_connection_was_lost_does_not_count_in_the_next() {
        let mut lab = Lab::new(false, (mic("desk"), VoiceOutput::Test), &[]);
        let look = lab.devices.next();
        assert!(timeout(MS(30), look).await.is_err());
        // The look that runs still misses it.
        lab.connect(Some(&["desk"]));
        lab.devices.begin();
        assert!(lab.step().await.unwrap() == (MS(100), None));
        assert_eq!(lab.looks.load(Ordering::Relaxed), 2);
        assert!(lab.devices.microphone_there());
        lab.devices.begin();
        assert!(!lab.devices.microphone_there(), "it can be gone since");

        // Speakers that are opened again have to last again.
        let mut lab = Lab::new(true, (VoiceInput::DEFAULT, to("headset")), &["headset"]);
        lab.lose();
        lab.step().await.unwrap();
        assert_eq!(lab.log(), ["silence", "SpeakersGone", "headset"]);
        tokio::time::advance(Duration::from_secs(30)).await;
        assert!(lab.devices.begin() == to("headset"));
        assert_eq!(lab.step().await.unwrap().0, SETTLE);
        assert_eq!(lab.log(), ["SpeakersBack"]);
    }

    #[tokio::test(start_paused = true)]
    async fn a_chosen_microphone_opens_only_while_it_was_seen() {
        let choice = (mic("desk"), VoiceOutput::Speakers(None));
        let mut lab = Lab::new(false, choice, &["desk"]);
        assert!(!lab.devices.microphone_there(), "nobody has looked yet");
        assert!(lab.step().await.unwrap() == (MS(100), None));
        lab.connect(Some(&["camera"]));
        // It is looked for at once when it opens, not only two seconds later.
        assert!(lab.devices.microphone_there());
        assert!(lab.step().await.unwrap() == (MS(100), Some(Microphone::Gone)));
        assert!(!lab.devices.microphone_there());
        assert!(lab.step().await.unwrap().0 == MS(100));
        // Also while nobody opens it. A look that failed says nothing.
        assert_eq!(lab.step().await.unwrap().0, MS(2100));
        lab.connect(None);
        lab.step().await.unwrap();
        assert!(!lab.devices.microphone_there());
        lab.connect(Some(&["camera", "desk"]));
        assert!(lab.step().await.unwrap() == (MS(100), None));
        assert!(lab.devices.microphone_there());
        // Nobody can say anything about the next one before a look.
        let other = (mic("camera"), VoiceOutput::Speakers(None));
        lab.person.send_replace(other);
        assert!(lab.devices.choice_waits());
        lab.step().await.unwrap();
        assert!(!lab.devices.choice_waits());
        assert!(!lab.devices.microphone_there());
        assert!(lab.step().await.unwrap() == (MS(100), None));
        assert!(lab.devices.microphone_there());
        // A name is all that has to be looked for.
        for input in [VoiceInput::DEFAULT, cleaned()] {
            lab.connect(Some(&[]));
            let other = (input, VoiceOutput::Speakers(None));
            lab.person.send_replace(other);
            lab.step().await.unwrap();
            assert!(lab.devices.microphone_there());
        }
        // Here the system says when one is gone.
        let choice = (mic("desk"), VoiceOutput::Speakers(None));
        let mut lab = Lab::new(true, choice, &[]);
        assert!(lab.devices.microphone_there());
    }

    #[tokio::test(start_paused = true)]
    async fn somebody_who_wants_to_speak_does_not_wait_for_the_next_look() {
        let choice = (mic("desk"), VoiceOutput::Speakers(None));
        let mut lab = Lab::new(false, choice, &[]);
        assert!(lab.step().await.unwrap().1 == Some(Microphone::Gone));
        lab.connect(Some(&["desk"]));
        let start = Instant::now();
        let look = timeout(MS(30), lab.devices.look()).await;
        assert!(look.is_err(), "a released key ends the wait");
        let event = lab.devices.look().await;
        assert_eq!(start.elapsed(), MS(100));
        assert_eq!(lab.looks.load(Ordering::Relaxed), 2);
        assert!(lab.devices.apply(event, |_| false) == (None, None));
        assert!(lab.devices.microphone_there());
    }

    #[tokio::test(start_paused = true)]
    async fn a_press_does_not_start_a_look_over_that_runs() {
        let choice = (mic("desk"), VoiceOutput::Speakers(None));
        let mut lab = Lab::new(false, choice, &["desk"]);
        for _ in 0..3 {
            let look = lab.devices.next();
            assert!(timeout(MS(30), look).await.is_err());
            assert!(!lab.devices.microphone_there());
        }
        assert_eq!(lab.step().await.unwrap().0, MS(10));
        assert_eq!(lab.looks.load(Ordering::Relaxed), 1);
    }

    #[tokio::test(start_paused = true)]
    async fn a_choice_drops_a_look_that_began_before_it() {
        let mut lab = Lab::new(false, (VoiceInput::DEFAULT, to("headset")), &[]);
        // A dropped wait goes on with the same look.
        for _ in 0..3 {
            let next = lab.devices.next();
            assert!(timeout(MS(30), next).await.is_err());
        }
        assert_eq!(lab.looks.load(Ordering::Relaxed), 1);
        lab.connect(Some(&["screen"]));
        lab.person.send_replace((VoiceInput::DEFAULT, to("screen")));
        assert!(lab.step().await.unwrap().0.is_zero());
        assert_eq!(lab.log(), [""; 0]);
        assert_eq!(lab.step().await.unwrap().0, MS(100));
        assert_eq!(lab.looks.load(Ordering::Relaxed), 2);
        assert_eq!(lab.log(), ["screen"]);
    }

    #[tokio::test]
    #[ignore = "requires installed input and output endpoints, no capture"]
    async fn named_voice_routes_are_found_by_repeat_looks() {
        let start = Instant::now();
        let found = scan().await.unwrap();
        println!("first look {:?}", start.elapsed());
        let (_person, choices) = watch::channel((
            VoiceInput::Microphone {
                device: Some(found.inputs[0].clone()),
                processing: VoiceProcessing::OFF,
            },
            VoiceOutput::Speakers(Some(found.outputs[0].clone())),
        ));
        let mut devices = Devices::with(choices, false, Box::new(|| Box::pin(scan())));
        let mut opened = 0;
        for _ in 0..3 {
            let start = Instant::now();
            let event = devices.next().await;
            let (mic, said) = devices.apply(event, |output| {
                assert!(*output != VoiceOutput::Silent);
                opened += 1;
                true
            });
            assert!(mic.is_none() && said.is_none());
            println!("look {:?}", start.elapsed());
        }
        assert_eq!(opened, 1);
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    #[ignore = "requires the private PulseAudio server from scripts/test-linux-voice-devices.sh"]
    async fn losing_a_named_pulse_route_never_uses_another_and_finds_it_again() {
        use std::process::Command;

        let socket = std::env::var("CLARITY_TEST_PULSE_SOCKET").expect("private test socket");
        assert_eq!(
            std::env::var("PULSE_SERVER").unwrap(),
            format!("unix:{socket}")
        );
        let pactl = |args: &[&str]| {
            let result = Command::new("pactl").args(args).output().unwrap();
            assert!(result.status.success(), "virtual audio setup failed");
            String::from_utf8(result.stdout).unwrap().trim().to_owned()
        };
        let initial = VoiceDevices::discover().unwrap();
        // The null sink also exposes a monitor. It must never be a microphone.
        assert_eq!((initial.inputs.len(), initial.outputs.len()), (1, 1));
        for (module, name) in [
            ("module-null-source", "source_name=clarity_mic"),
            ("module-null-sink", "sink_name=clarity_speakers"),
        ] {
            let load = || pactl(&["load-module", module, name]);
            let id = load();
            let now = VoiceDevices::discover().unwrap();
            let added = |now: &[AudioDevice], before: &[AudioDevice]| {
                now.iter().find(|d| !before.contains(d)).cloned()
            };
            let mic = added(&now.inputs, &initial.inputs);
            let output = added(&now.outputs, &initial.outputs);
            assert_eq!(mic.is_some(), module == "module-null-source");
            assert_eq!(output.is_some(), module == "module-null-sink");
            let is_mic = mic.is_some();
            let input = VoiceInput::Microphone {
                device: mic,
                processing: VoiceProcessing::OFF,
            };
            let (_person, choices) = watch::channel((input, VoiceOutput::Speakers(output)));
            let mut devices = Devices::new(choices);
            let mut log = vec![];
            let mut step = async |devices: &mut Devices| {
                let next = devices.next();
                let event = timeout(Duration::from_secs(10), next)
                    .await
                    .expect("a look");
                let (mic, said) = devices.apply(event, |output| {
                    log.push(*output != VoiceOutput::Silent);
                    true
                });
                (mic, said, std::mem::take(&mut log))
            };
            let (mic, said, opened) = step(&mut devices).await;
            assert!(mic.is_none() && said.is_none());
            assert_eq!(opened, if is_mic { vec![] } else { vec![true] });
            pactl(&["unload-module", &id]);
            let (mic, said, opened) = step(&mut devices).await;
            if is_mic {
                assert!(mic == Some(Microphone::Gone) && said.is_none());
            } else {
                assert_eq!(said, Some(VoiceEvent::SpeakersGone));
                assert_eq!(opened, [false]);
                let (_, said, opened) = step(&mut devices).await;
                assert!(said.is_none() && opened.is_empty(), "still gone");
                let restored = load();
                assert_eq!(step(&mut devices).await.2, [true]);
                let back = step(&mut devices).await.1;
                assert_eq!(back, Some(VoiceEvent::SpeakersBack));
                pactl(&["unload-module", &restored]);
            }
            let remaining = VoiceDevices::discover().unwrap();
            assert!(remaining.inputs == initial.inputs && remaining.outputs == initial.outputs);
        }
    }
}
