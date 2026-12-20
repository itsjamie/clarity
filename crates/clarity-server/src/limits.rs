//! Per-process admission budgets shared by both WebSocket endpoints.
use std::sync::Arc;

use anyhow::{Context, Result, ensure};
use axum::http::StatusCode;
use clarity_protocol::ErrorCode;
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

use crate::app::AppError;

#[derive(Clone, Debug)]
pub struct LimitConfig {
    pub websockets: usize,
    pub unauthenticated: usize,
    pub presence: usize,
    pub presence_history: usize,
    pub rate_limit_keys: usize,
}

impl Default for LimitConfig {
    fn default() -> Self {
        Self {
            websockets: 2000,
            unauthenticated: 128,
            presence: 1000,
            presence_history: 4096,
            rate_limit_keys: 65536,
        }
    }
}

impl LimitConfig {
    pub fn from_env() -> Result<Self> {
        let defaults = Self::default();
        Ok(Self {
            websockets: limit("MAX_WEBSOCKETS", defaults.websockets)?,
            unauthenticated: limit("MAX_UNAUTHENTICATED_WEBSOCKETS", defaults.unauthenticated)?,
            presence: limit("MAX_PRESENCE_WEBSOCKETS", defaults.presence)?,
            presence_history: limit("MAX_PRESENCE_HISTORY", defaults.presence_history)?,
            rate_limit_keys: limit("MAX_RATE_LIMIT_KEYS", defaults.rate_limit_keys)?,
        })
    }
}

fn limit(name: &str, default: usize) -> Result<usize> {
    let Some(raw) = std::env::var_os(name) else {
        return Ok(default);
    };
    let n: usize = raw
        .to_string_lossy()
        .parse()
        .with_context(|| format!("invalid {name}"))?;
    ensure!(
        (1..=Semaphore::MAX_PERMITS).contains(&n),
        "{name} must be positive and within semaphore limits"
    );
    Ok(n)
}

#[derive(Clone)]
struct Budget {
    capacity: usize,
    permits: Arc<Semaphore>,
}

impl Budget {
    fn new(capacity: usize) -> Self {
        Self {
            capacity,
            permits: Arc::new(Semaphore::new(capacity)),
        }
    }

    fn acquire(&self) -> Result<OwnedSemaphorePermit, AppError> {
        self.permits.clone().try_acquire_owned().map_err(|_| {
            AppError::new(
                StatusCode::SERVICE_UNAVAILABLE,
                ErrorCode::RateLimited,
                "Server connection capacity reached. Try again later.",
            )
        })
    }

    fn used(&self) -> usize {
        self.capacity - self.permits.available_permits()
    }
}

#[derive(Clone)]
pub struct SocketLimits {
    total: Budget,
    pending: Budget,
    presence: Budget,
}

/// Acquired before upgrade. Failure at any step drops earlier reservations.
/// Authentication consumes this lease, returning only the long-lived permits.
pub(crate) struct Handshake {
    _pending: OwnedSemaphorePermit,
    session: SessionPermits,
}

pub(crate) struct SessionPermits {
    _total: OwnedSemaphorePermit,
    _presence: Option<OwnedSemaphorePermit>,
}

impl Handshake {
    pub(crate) fn authenticated(self) -> SessionPermits {
        self.session
    }
}

impl SocketLimits {
    pub fn new(limits: &LimitConfig) -> Self {
        Self {
            total: Budget::new(limits.websockets),
            pending: Budget::new(limits.unauthenticated),
            presence: Budget::new(limits.presence),
        }
    }

    pub(crate) fn reserve(&self, presence: bool) -> Result<Handshake, AppError> {
        Ok(Handshake {
            _pending: self.pending.acquire()?,
            session: SessionPermits {
                _total: self.total.acquire()?,
                _presence: presence.then(|| self.presence.acquire()).transpose()?,
            },
        })
    }

    pub fn active(&self) -> usize {
        self.total.used()
    }
    pub fn pending(&self) -> usize {
        self.pending.used()
    }
    pub fn presence(&self) -> usize {
        self.presence.used()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn upgrades_share_capacity_and_release_every_partial_reservation() {
        let sockets = SocketLimits::new(&LimitConfig {
            websockets: 2,
            unauthenticated: 1,
            presence: 1,
            ..Default::default()
        });
        let pending = sockets.reserve(true).expect("presence upgrade");
        assert!(sockets.clone().reserve(false).is_err());
        assert_eq!(sockets.pending(), 1);
        let presence = pending.authenticated();
        assert!(sockets.reserve(true).is_err());
        assert_eq!(sockets.active(), 1);
        assert_eq!(sockets.pending(), 0);
        let room = sockets.reserve(false).expect("signaling").authenticated();
        assert!(sockets.reserve(false).is_err());
        assert_eq!(sockets.pending(), 0);
        drop(presence);
        drop(room);
        drop(sockets.reserve(true).expect("abandoned upgrade"));
        assert_eq!(
            (sockets.active(), sockets.pending(), sockets.presence()),
            (0, 0, 0)
        );
    }
}
