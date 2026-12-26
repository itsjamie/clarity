//! Run from the repository root with cargo run --release -p clarity-server --example simulated_users.
use clarity_core::{Audience, Hosting, PresenceHandle, PresenceRegistry, SystemClock};
use clarity_protocol::{HostedRoom, PresenceServerMessage, SharingState};
use clarity_server::rate_limit::RateLimitService;
use std::{
    sync::{Arc, Barrier},
    time::{Duration, Instant},
};
use tokio::sync::mpsc;

fn report(name: &str, users: usize, workers: usize, mut samples: Vec<Duration>) {
    samples.sort_unstable();
    let percentile = |p: usize| samples[(p * samples.len()).div_ceil(100) - 1].as_secs_f64() * 1e6;
    println!(
        "{name},{users},{workers},{},{:.3},{:.3},{:.3}",
        samples.len(),
        percentile(50),
        percentile(95),
        percentile(99)
    );
}

fn rate_limit(users: usize, workers: usize) {
    let keys: Vec<_> = (0..users).map(|i| format!("user-{i}")).collect();
    let limiter = RateLimitService::per_minute();
    let since = Instant::now();
    for key in &keys {
        assert!(limiter.check("create", key, 60));
    }
    let barrier = Barrier::new(workers);
    let samples = std::thread::scope(|scope| {
        let handles: Vec<_> = (0..workers)
            .map(|worker| {
                let keys = &keys;
                let limiter = &limiter;
                let barrier = &barrier;
                scope.spawn(move || {
                    let mut samples = Vec::with_capacity(2000);
                    barrier.wait();
                    for i in 0..2200 {
                        let key = &keys[((i * workers + worker) * 127) % users];
                        let start = Instant::now();
                        let accepted = limiter.check("create", key, 60);
                        let elapsed = start.elapsed();
                        assert!(accepted);
                        if i >= 200 {
                            samples.push(elapsed);
                        }
                    }
                    samples
                })
            })
            .collect();
        handles
            .into_iter()
            .flat_map(|h| h.join().unwrap())
            .collect()
    });
    assert!(
        since.elapsed() < Duration::from_secs(60),
        "seeded buckets expired"
    );
    report("rate_limit", users, workers, samples);
}

async fn presence(users: usize) {
    let registry = PresenceRegistry::new(Arc::new(SystemClock));
    let (host_tx, _host_rx) = mpsc::channel(64);
    let host = registry
        .connect("host".into(), PresenceHandle::new(host_tx).0)
        .await
        .unwrap();
    let friends: Vec<_> = (0..4).map(|i| format!("friend-{i}")).collect();
    registry
        .subscribe(host, friends.clone(), None)
        .await
        .unwrap();
    let mut receivers = Vec::new();
    for friend in friends {
        let (tx, rx) = mpsc::channel(64);
        let id = registry
            .connect(friend, PresenceHandle::new(tx).0)
            .await
            .unwrap();
        registry
            .subscribe(id, vec!["host".into()], None)
            .await
            .unwrap();
        receivers.push(rx);
    }
    registry
        .announce(
            host,
            Some(Hosting {
                room: HostedRoom {
                    room_id: "room".into(),
                    viewer_url: "https://example.invalid/r/room".into(),
                    viewer_count: 0,
                    sharing_state: SharingState::Live,
                },
                audience: Audience::Friends,
            }),
        )
        .await
        .unwrap();
    let mut bystanders = Vec::new();
    for i in 5..users {
        let (tx, rx) = mpsc::channel(1);
        registry
            .connect(format!("user-{i}"), PresenceHandle::new(tx).0)
            .await
            .unwrap();
        bystanders.push(rx);
    }
    let mut samples = Vec::new();
    for i in 0..210 {
        let count = 1 + i % 2;
        let start = Instant::now();
        registry
            .room_updated("room".into(), count, SharingState::Live)
            .await
            .unwrap();
        for rx in &mut receivers {
            loop {
                let msg = rx.recv().await.expect("registry alive");
                if let PresenceServerMessage::Update { friend, .. } = msg
                    && friend.code == "host"
                    && friend
                        .hosting
                        .is_some_and(|room| room.viewer_count == count)
                {
                    break;
                }
            }
        }
        if i >= 10 {
            samples.push(start.elapsed());
        }
    }
    for rx in &mut bystanders {
        assert!(rx.try_recv().is_err());
    }
    registry.shutdown().await;
    report("presence", users, 1, samples);
}

#[tokio::main(flavor = "multi_thread", worker_threads = 2)]
async fn main() {
    println!("operation,users,callers,samples,p50_us,p95_us,p99_us");
    for users in [1000, 10000, 10001, 12000] {
        for workers in [1, 4] {
            rate_limit(users, workers);
        }
    }
    for users in [128, 512, 2048] {
        tokio::time::timeout(Duration::from_secs(120), presence(users))
            .await
            .expect("presence delivery timed out");
    }
}
