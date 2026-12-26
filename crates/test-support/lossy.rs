//! A network between two peers of a test on 127.0.0.1. A rule for each
//! direction says how long a packet takes, or that it never arrives. The test
//! exchanges the candidates of the peers through it, so that they send
//! everything to the network instead of to each other.

use std::{
    net::{Ipv4Addr, UdpSocket},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU16, Ordering::SeqCst},
        mpsc,
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

/// What a network can tell of a packet. The rest is encrypted.
#[derive(Clone, Copy, Debug)]
pub struct Packet {
    /// What kind of sound or picture it carries. None is for reports, requests
    /// and the connection itself.
    pub format: Option<u8>,
    pub bytes: usize,
}

impl Packet {
    fn read(data: &[u8]) -> Self {
        let format = match data {
            [128..=191, 192..=223, ..] => None,
            [128..=191, format, ..] => Some(format & 0x7f),
            _ => None,
        };
        Self {
            format,
            bytes: data.len(),
        }
    }
}

/// How long a packet takes. None loses it. No packet overtakes another one.
pub type Rule = Box<dyn FnMut(Packet) -> Option<Duration> + Send>;

pub struct Lossy {
    /// The ports of both peers.
    sender: Arc<AtomicU16>,
    receiver: Arc<AtomicU16>,
    /// Where the receiver finds the sender, and the other way round.
    as_sender: Arc<UdpSocket>,
    as_receiver: Arc<UdpSocket>,
    open: Arc<AtomicBool>,
    threads: Vec<JoinHandle<()>>,
}

impl Lossy {
    /// `media` is the way from the peer that sends media to the one that
    /// receives it, and `back` is the other way.
    pub fn new(media: Rule, back: Rule) -> Self {
        let bind = || Arc::new(UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).expect("a port"));
        let mut network = Self {
            sender: Arc::default(),
            receiver: Arc::default(),
            as_sender: bind(),
            as_receiver: bind(),
            open: Arc::new(AtomicBool::new(true)),
            threads: Vec::new(),
        };
        let (sender, receiver) = (network.as_sender.clone(), network.as_receiver.clone());
        network.carry(&receiver, &sender, network.receiver.clone(), media);
        network.carry(&sender, &receiver, network.sender.clone(), back);
        network
    }

    /// What the receiver hears of a candidate of the sender. None is for the
    /// ones that this network doesn't carry.
    pub fn to_receiver(&self, candidate: &str) -> Option<String> {
        moved(candidate, &self.sender, &self.as_sender)
    }

    /// What the sender hears of a candidate of the receiver.
    pub fn to_sender(&self, candidate: &str) -> Option<String> {
        moved(candidate, &self.receiver, &self.as_receiver)
    }

    /// Takes what comes in at one socket, and sends it from the other one.
    fn carry(
        &mut self,
        at: &Arc<UdpSocket>,
        from: &Arc<UdpSocket>,
        to: Arc<AtomicU16>,
        mut rule: Rule,
    ) {
        let (at, from, open) = (at.clone(), from.clone(), self.open.clone());
        let (travel, travelling) = mpsc::channel::<(Instant, Vec<u8>)>();
        self.threads.push(thread::spawn(move || {
            let mut data = [0; 2048];
            while open.load(SeqCst) {
                // Windows tells here that a peer has already closed its port.
                let Ok((length, _)) = at.recv_from(&mut data) else {
                    continue;
                };
                let arrived = Instant::now();
                let data = &data[..length];
                if let Some(takes) = rule(Packet::read(data)) {
                    let _ = travel.send((arrived + takes, data.to_vec()));
                }
            }
        }));
        self.threads.push(thread::spawn(move || {
            for (due, data) in travelling {
                thread::sleep(due.saturating_duration_since(Instant::now()));
                let _ = from.send_to(&data, (Ipv4Addr::LOCALHOST, to.load(SeqCst)));
            }
        }));
    }
}

impl Drop for Lossy {
    fn drop(&mut self) {
        self.open.store(false, SeqCst);
        // Wakes them. With a time limit for reading, Windows would lose some of
        // the packets that arrive at its end.
        for socket in [&self.as_sender, &self.as_receiver] {
            let _ = socket.send_to(&[], socket.local_addr().expect("port"));
        }
        for thread in self.threads.drain(..) {
            let _ = thread.join();
        }
    }
}

/// `candidate:<foundation> <component> UDP <priority> 127.0.0.1 <port> typ ...`
fn moved(candidate: &str, home: &AtomicU16, to: &UdpSocket) -> Option<String> {
    let mut fields: Vec<_> = candidate.split(' ').collect();
    let local = fields.get(4) == Some(&"127.0.0.1") && fields[2].eq_ignore_ascii_case("udp");
    let own = fields.get(5)?.parse().ok().filter(|_| local)?;
    home.store(own, SeqCst);
    let port = to.local_addr().expect("port").port().to_string();
    fields[5] = &port;
    Some(fields.join(" "))
}

/// Picks `share` of all packets, in runs of `run`. The same seed picks the
/// same ones.
pub struct Chance {
    seed: u64,
    start: f64,
    run: u32,
    left: u32,
}

impl Chance {
    pub fn new(share: f64, run: u32, seed: u64) -> Self {
        Self {
            seed,
            start: share / (share + f64::from(run) * (1.0 - share)),
            run,
            left: 0,
        }
    }

    pub fn strikes(&mut self) -> bool {
        if self.left == 0 {
            // SplitMix64
            self.seed = self.seed.wrapping_add(0x9e37_79b9_7f4a_7c15);
            let mut z = self.seed;
            z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
            z ^= z >> 31;
            if (z >> 11) as f64 / (1_u64 << 53) as f64 >= self.start {
                return false;
            }
            self.left = self.run;
        }
        self.left -= 1;
        true
    }
}

#[test]
fn chance_strikes_the_same_packets_again_and_as_many_as_it_should() {
    for (share, run) in [(0.005, 1), (0.1, 1), (0.01, 5), (0.01, 30)] {
        let strikes = |seed| {
            let mut chance = Chance::new(share, run, seed);
            (0..200_000).map(|_| chance.strikes()).collect::<Vec<_>>()
        };
        let struck = strikes(7);
        assert_eq!(struck, strikes(7));
        assert_ne!(struck, strikes(8));
        let part = struck.iter().filter(|&&lost| lost).count() as f64 / 200_000.0;
        assert!((part / share - 1.0).abs() < 0.2, "{part} for {share}");
        let runs = struck.chunk_by(|a, b| a == b).filter(|run| run[0]);
        assert!(
            runs.into_iter()
                .all(|lost| lost.len() % run as usize == 0 || lost.len() < run as usize)
        );
    }
}

#[test]
fn packets_take_their_time_and_the_lost_ones_never_arrive() {
    let peers = [0, 1].map(|_| UdpSocket::bind("127.0.0.1:0").unwrap());
    let candidate = |peer: &UdpSocket| {
        let port = peer.local_addr().unwrap().port();
        format!("candidate:1 1 UDP 2015363327 127.0.0.1 {port} typ host")
    };
    let takes = Duration::from_millis(30);
    let network = Lossy::new(
        Box::new(move |packet| (packet.format != Some(97)).then_some(takes)),
        Box::new(move |_| Some(takes)),
    );
    let port = |candidate: Option<String>| -> u16 {
        candidate
            .unwrap()
            .split(' ')
            .nth(5)
            .unwrap()
            .parse()
            .unwrap()
    };
    let sender = port(network.to_receiver(&candidate(&peers[0])));
    let receiver = port(network.to_sender(&candidate(&peers[1])));
    let tcp = "candidate:2 1 TCP 1015021823 127.0.0.1 9 typ host tcptype active";
    assert_eq!(network.to_receiver(tcp), None);

    let started = Instant::now();
    for format in [96, 97, 98] {
        peers[0]
            .send_to(&[128, format, 1], ("127.0.0.1", receiver))
            .unwrap();
    }
    let mut data = [0; 100];
    peers[1]
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    for format in [96, 98] {
        let (length, from) = peers[1].recv_from(&mut data).unwrap();
        assert_eq!(
            (&data[..length], from.port()),
            (&[128, format, 1][..], sender)
        );
    }
    assert!(started.elapsed() >= takes);

    peers[1].send_to(b"answer", ("127.0.0.1", sender)).unwrap();
    peers[0]
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    let (length, from) = peers[0].recv_from(&mut data).unwrap();
    assert_eq!((&data[..length], from.port()), (&b"answer"[..], receiver));
}
