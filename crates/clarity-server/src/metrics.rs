//! Fixed, aggregate series only. Never use request or peer data as labels.
use crate::AppState;
use axum::{Router, extract::State, response::IntoResponse, routing::get};
use std::{
    fmt::Write,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering::Relaxed},
    },
    time::Instant,
};

#[derive(Clone)]
pub struct Metrics(Arc<Counters>);

struct Counters {
    expired: AtomicU64,
    closed: AtomicU64,
    resumes: AtomicU64,
    restarts: AtomicU64,
    timeouts: AtomicU64,
    playback: [AtomicU64; PLAYBACK.len()],
    started: Instant,
    peers: [AtomicU64; 2],
    joins: AtomicU64,
    failures: AtomicU64,
    refreshes: AtomicU64,
    created: AtomicU64,
    limited: AtomicU64,
    unavailable: AtomicU64,
}

pub struct Connection(Metrics, usize);
impl Drop for Connection {
    fn drop(&mut self) {
        self.0.0.peers[self.1].fetch_sub(1, Relaxed);
    }
}

impl Default for Metrics {
    fn default() -> Self {
        Self(Arc::new(Counters {
            expired: 0.into(),
            closed: 0.into(),
            resumes: 0.into(),
            restarts: 0.into(),
            timeouts: 0.into(),
            playback: Default::default(),
            started: Instant::now(),
            peers: Default::default(),
            joins: 0.into(),
            failures: 0.into(),
            refreshes: 0.into(),
            created: 0.into(),
            limited: 0.into(),
            unavailable: 0.into(),
        }))
    }
}

impl Metrics {
    pub(crate) fn room_ended(&self, expired: bool) {
        (if expired {
            &self.0.expired
        } else {
            &self.0.closed
        })
        .fetch_add(1, Relaxed);
    }
    pub(crate) fn heartbeat_timeout(&self) {
        self.0.timeouts.fetch_add(1, Relaxed);
    }
    pub(crate) fn resumed(&self) {
        self.0.resumes.fetch_add(1, Relaxed);
    }
    pub(crate) fn restart(&self) {
        self.0.restarts.fetch_add(1, Relaxed);
    }
    #[must_use]
    pub fn authenticated(&self, presenter: bool) -> Connection {
        let index = usize::from(presenter);
        self.0.peers[index].fetch_add(1, Relaxed);
        self.0.joins.fetch_add(1, Relaxed);
        Connection(self.clone(), index)
    }
    pub fn auth_failed(&self) {
        self.0.failures.fetch_add(1, Relaxed);
    }
    pub fn refresh(&self) {
        self.0.refreshes.fetch_add(1, Relaxed);
    }
    pub(crate) fn response(&self, status: u16) {
        match status {
            201 => &self.0.created,
            429 => &self.0.limited,
            503 => &self.0.unavailable,
            _ => return,
        }
        .fetch_add(1, Relaxed);
    }
}

const PLAYBACK: [&str; 8] = [
    "started",
    "frame_under_3s",
    "frame_3_to_10s",
    "frame_over_10s",
    "direct",
    "relay",
    "failed",
    "interrupted",
];

/// Anonymous, advisory reports. Only fixed event names affect counters.
pub(crate) async fn playback(
    State(state): State<AppState>,
    axum::extract::ConnectInfo(remote): axum::extract::ConnectInfo<std::net::SocketAddr>,
    headers: axum::http::HeaderMap,
    body: axum::body::Bytes,
) -> axum::http::StatusCode {
    use axum::http::StatusCode;
    if crate::app::validate_origin(&state.config, &headers).is_err() {
        return StatusCode::FORBIDDEN;
    }
    let ip = crate::client_ip::client_ip(remote, &headers, state.config.trusted_proxy_hops);
    if !state.rate_limits.check("playback", &ip.to_string(), 120) {
        return StatusCode::TOO_MANY_REQUESTS;
    }
    let Some(index) = PLAYBACK
        .iter()
        .position(|name| name.as_bytes() == body.as_ref())
    else {
        return StatusCode::BAD_REQUEST;
    };
    state.metrics.0.playback[index].fetch_add(1, Relaxed);
    StatusCode::NO_CONTENT
}

/// Only mounted on the dedicated monitoring listener.
pub fn router(state: AppState) -> Router {
    Router::new()
        .route("/metrics", get(scrape))
        .with_state(state)
}
async fn scrape(State(state): State<AppState>) -> impl IntoResponse {
    let mut out = String::new();
    if state.groups.is_some() {
        let verified = backup_timestamp(std::path::Path::new("/run/clarity-backup/verified")).await;
        writeln!(
            out,
            "# TYPE clarity_group_backup_verified_timestamp_seconds gauge\nclarity_group_backup_verified_timestamp_seconds {verified}"
        )
        .unwrap();
    }
    #[cfg(target_os = "linux")]
    if let Ok(status) = std::fs::read_to_string("/proc/self/status") {
        process_gauges(&status, &mut out);
    }
    if let Some(voice) = state.groups.as_ref().and_then(|g| g.voice.as_ref()) {
        let up = u8::from(voice.control_available().await);
        writeln!(
            out,
            "# TYPE clarity_voice_control_up gauge\nclarity_voice_control_up {up}"
        )
        .unwrap();
    }
    let counters = &state.metrics.0;
    let (queued, full) = state.registry.queue_depth().await;
    writeln!(out, "# TYPE clarity_playback_total counter").unwrap();
    for (event, count) in PLAYBACK.iter().zip(&counters.playback) {
        writeln!(
            out,
            "clarity_playback_total{{event=\"{event}\"}} {}",
            count.load(Relaxed)
        )
        .unwrap();
    }
    for (name, value) in [
        ("rooms_expired_total", counters.expired.load(Relaxed)),
        ("rooms_closed_total", counters.closed.load(Relaxed)),
        ("signaling_resumes_total", counters.resumes.load(Relaxed)),
        ("heartbeat_timeouts_total", counters.timeouts.load(Relaxed)),
        ("ice_restart_signals_total", counters.restarts.load(Relaxed)),
        ("queued_commands", queued as u64),
        ("full_room_queues", full as u64),
        ("uptime_seconds", counters.started.elapsed().as_secs()),
        ("rooms", state.registry.len().await as u64),
        ("room_limit", state.config.room_actor.maximum_rooms as u64),
        ("unclaimed_rooms", state.registry.unclaimed_count() as u64),
        (
            "unclaimed_room_limit",
            state.config.room_actor.maximum_unclaimed_rooms as u64,
        ),
        ("websockets", state.sockets.active() as u64),
        ("unauthenticated_websockets", state.sockets.pending() as u64),
        ("presence_websockets", state.sockets.presence() as u64),
        ("presenter_connections", counters.peers[1].load(Relaxed)),
        ("viewer_connections", counters.peers[0].load(Relaxed)),
        ("auth_success_total", counters.joins.load(Relaxed)),
        ("auth_failure_total", counters.failures.load(Relaxed)),
        ("ice_refresh_total", counters.refreshes.load(Relaxed)),
        ("room_creations_total", counters.created.load(Relaxed)),
        ("http_rate_limited_total", counters.limited.load(Relaxed)),
        ("http_unavailable_total", counters.unavailable.load(Relaxed)),
    ]
    .into_iter()
    .chain(state.groups.iter().flat_map(crate::groups::Groups::metrics))
    {
        let kind = if name.ends_with("_total") {
            "counter"
        } else {
            "gauge"
        };
        writeln!(out, "# TYPE clarity_{name} {kind}\nclarity_{name} {value}").unwrap();
    }
    (
        [("content-type", "text/plain; version=0.0.4; charset=utf-8")],
        out,
    )
}

// Only accept the single Unix timestamp written by the host job. Missing,
// failed or malformed receipts must never suppress the backup alert.
async fn backup_timestamp(path: &std::path::Path) -> u64 {
    use tokio::io::AsyncReadExt;
    let Ok(file) = tokio::fs::File::open(path).await else {
        return 0;
    };
    let mut text = String::new();
    if file.take(22).read_to_string(&mut text).await.is_err() {
        return 0;
    }
    text.strip_suffix('\n')
        .filter(|s| s.len() <= 20 && s.bytes().all(|b| b.is_ascii_digit()))
        .and_then(|s| s.parse().ok())
        .unwrap_or(0)
}

#[cfg(any(target_os = "linux", test))]
fn process_gauges(status: &str, out: &mut String) {
    for (prefix, metric, scale) in [
        ("VmRSS:", "resident_memory_bytes", 1024),
        ("Threads:", "threads", 1),
    ] {
        if let Some(value) = status
            .lines()
            .find_map(|line| line.strip_prefix(prefix))
            .and_then(|raw| raw.split_whitespace().next())
            .and_then(|raw| raw.parse::<u64>().ok())
            .and_then(|n| n.checked_mul(scale))
        {
            writeln!(
                out,
                "# TYPE clarity_process_{metric} gauge\nclarity_process_{metric} {value}"
            )
            .unwrap();
        }
    }
}

#[cfg(test)]
mod tests {
    #[tokio::test]
    async fn only_a_complete_backup_receipt_reports_a_timestamp() {
        let path = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        assert_eq!(super::backup_timestamp(&path).await, 0);
        for invalid in [
            "0\n",
            "private",
            "123",
            "123\n456\n",
            "123\nprivate",
            "+123\n",
        ] {
            std::fs::write(&path, invalid).unwrap();
            assert_eq!(super::backup_timestamp(&path).await, 0);
        }
        std::fs::write(&path, "1800000000\n").unwrap();
        assert_eq!(super::backup_timestamp(&path).await, 1_800_000_000);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn process_metrics_only_export_selected_numeric_fields() {
        let mut out = String::new();
        super::process_gauges("Name: private\nVmRSS:\t123 kB\nThreads: 4\n", &mut out);
        assert!(out.contains("clarity_process_resident_memory_bytes 125952"));
        assert!(out.contains("clarity_process_threads 4"));
        assert!(!out.contains("private"));
    }
}
