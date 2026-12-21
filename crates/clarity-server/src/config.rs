use std::{collections::HashSet, env, net::SocketAddr};

use anyhow::{Context, Result, bail};
use clarity_core::{MAXIMUM_VIEWERS_LIMIT, RoomActorConfig, TurnConfig};
use secrecy::{ExposeSecret, SecretString};
use time::Duration;
use url::Url;

/// Allow a presenter plus ten viewers on one NAT and a full reconnect wave.
pub const DEFAULT_AUTH_RATE_LIMIT: u32 = 30;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Environment {
    Development,
    Production,
}

#[derive(Clone)]
pub struct AppConfig {
    pub environment: Environment,
    pub bind_address: SocketAddr,
    pub public_base_url: Url,
    pub allowed_origins: HashSet<String>,
    pub trusted_proxy_hops: usize,
    pub log_level: String,
    pub default_room_ttl: Duration,
    pub maximum_room_ttl: Duration,
    pub room_actor: RoomActorConfig,
    pub room_token_hmac_key: SecretString,
    pub resume_token_hmac_key: SecretString,
    pub websocket_auth_timeout: std::time::Duration,
    pub websocket_heartbeat_interval: std::time::Duration,
    pub websocket_heartbeat_timeout: std::time::Duration,
    pub websocket_max_message_bytes: usize,
    pub sdp_max_bytes: usize,
    pub ice_candidate_max_bytes: usize,
    pub room_creation_rate_limit: u32,
    pub websocket_connection_rate_limit: u32,
    pub auth_rate_limit: u32,
    pub signal_rate_limit: u32,
    pub group_command_rate_limit: u32,
    pub turn: TurnConfig,
}

impl std::fmt::Debug for AppConfig {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("AppConfig")
            .field("environment", &self.environment)
            .field("bind_address", &self.bind_address)
            .field("public_base_url", &self.public_base_url)
            .field("allowed_origins", &self.allowed_origins)
            .field("trusted_proxy_hops", &self.trusted_proxy_hops)
            .field("log_level", &self.log_level)
            .field("default_room_ttl", &self.default_room_ttl)
            .field("maximum_room_ttl", &self.maximum_room_ttl)
            .field("room_actor", &self.room_actor)
            .field("room_token_hmac_key", &"[REDACTED]")
            .field("resume_token_hmac_key", &"[REDACTED]")
            .field("turn", &self.turn)
            .finish_non_exhaustive()
    }
}

impl AppConfig {
    pub fn bind_address_from_env() -> Result<SocketAddr> {
        env_string("APP_BIND_ADDRESS", "127.0.0.1:3000")
            .parse()
            .context("APP_BIND_ADDRESS must be a socket address such as 127.0.0.1:3000")
    }

    pub fn from_env() -> Result<Self> {
        let environment = match env_string("APP_ENV", "development").as_str() {
            "development" => Environment::Development,
            "production" => Environment::Production,
            value => bail!("APP_ENV must be `development` or `production`, got `{value}`"),
        };
        let bind_address = Self::bind_address_from_env()?;
        let public_base_url = Url::parse(&env_string("PUBLIC_BASE_URL", "http://localhost:3000"))
            .context("PUBLIC_BASE_URL must be an absolute URL")?;
        if environment == Environment::Production && public_base_url.scheme() != "https" {
            bail!("PUBLIC_BASE_URL must use https in production");
        }
        let default_origin = public_base_url.origin().ascii_serialization();
        let mut allowed_origins = env_string("ALLOWED_ORIGINS", &default_origin)
            .split(',')
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_owned)
            .collect::<HashSet<_>>();
        if environment == Environment::Development {
            allowed_origins.insert("http://localhost:5173".to_owned());
            allowed_origins.insert("http://127.0.0.1:5173".to_owned());
        }

        let default_room_ttl_seconds = env_parse("DEFAULT_ROOM_TTL_SECONDS", 7_200_u64)?;
        let maximum_room_ttl_seconds = env_parse("MAX_ROOM_TTL_SECONDS", 28_800_u64)?;
        if default_room_ttl_seconds == 0 || default_room_ttl_seconds > maximum_room_ttl_seconds {
            bail!(
                "DEFAULT_ROOM_TTL_SECONDS must be positive and no greater than MAX_ROOM_TTL_SECONDS"
            );
        }
        let maximum_viewers_hard_limit =
            env_parse("MAX_VIEWERS_HARD_LIMIT", MAXIMUM_VIEWERS_LIMIT)?;
        if maximum_viewers_hard_limit == 0 || maximum_viewers_hard_limit > MAXIMUM_VIEWERS_LIMIT {
            bail!("MAX_VIEWERS_HARD_LIMIT must be between 1 and 10");
        }

        let room_key = secret_env(
            "ROOM_TOKEN_HMAC_KEY",
            environment,
            "development-room-token-key-change-before-production",
        )?;
        let resume_key = secret_env(
            "RESUME_TOKEN_HMAC_KEY",
            environment,
            "development-resume-token-key-change-before-production",
        )?;
        let turn_secret = secret_env(
            "TURN_SHARED_SECRET",
            environment,
            "development-turn-shared-secret-change-before-production",
        )?;

        let turn_host = env_string("TURN_HOST", "localhost");
        let turn_port = env_parse("TURN_PORT", 3_478_u16)?;
        let turns_port = env_parse("TURNS_PORT", 5_349_u16)?;
        if turn_port == 0 || turns_port == 0 || turn_host.trim().is_empty() {
            bail!("TURN_HOST and nonzero TURN_PORT and TURNS_PORT are required");
        }
        let mut turn_urls = vec![
            format!("stun:{turn_host}:{turn_port}"),
            format!("turn:{turn_host}:{turn_port}?transport=udp"),
            format!("turn:{turn_host}:{turn_port}?transport=tcp"),
        ];
        if tls_enabled(
            &env_string("TURN_TLS_CERT_PATH", ""),
            &env_string("TURN_TLS_KEY_PATH", ""),
        )? {
            turn_urls.push(format!("turns:{turn_host}:{turns_port}?transport=tcp"));
        }

        let signal_rate_limit = env_parse("SIGNAL_RATE_LIMIT", 240_u32)?;
        let config = Self {
            environment,
            bind_address,
            public_base_url,
            allowed_origins,
            trusted_proxy_hops: env_parse("TRUSTED_PROXY_HOPS", 0_usize)?,
            log_level: env_string("LOG_LEVEL", "info,clarity_server=debug"),
            default_room_ttl: seconds(default_room_ttl_seconds, "DEFAULT_ROOM_TTL_SECONDS")?,
            maximum_room_ttl: seconds(maximum_room_ttl_seconds, "MAX_ROOM_TTL_SECONDS")?,
            room_actor: RoomActorConfig {
                maximum_rooms: env_parse("MAX_ROOMS", RoomActorConfig::default().maximum_rooms)?,
                maximum_unclaimed_rooms: env_parse(
                    "MAX_UNCLAIMED_ROOMS",
                    RoomActorConfig::default().maximum_unclaimed_rooms,
                )?,
                unclaimed_room_ttl: seconds(
                    env_parse("UNCLAIMED_ROOM_TTL_SECONDS", 120_u64)?,
                    "UNCLAIMED_ROOM_TTL_SECONDS",
                )?,
                maximum_viewers_hard_limit,
                maximum_pending_viewers: env_parse("MAX_PENDING_VIEWERS", 16_usize)?,
                pending_viewer_ttl: seconds(
                    env_parse("PENDING_VIEWER_TTL_SECONDS", 120_u64)?,
                    "PENDING_VIEWER_TTL_SECONDS",
                )?,
                presenter_resume_grace: seconds(
                    env_parse("PRESENTER_RESUME_GRACE_SECONDS", 60_u64)?,
                    "PRESENTER_RESUME_GRACE_SECONDS",
                )?,
                viewer_resume_grace: seconds(
                    env_parse("VIEWER_RESUME_GRACE_SECONDS", 60_u64)?,
                    "VIEWER_RESUME_GRACE_SECONDS",
                )?,
                outbound_capacity: env_parse("WS_OUTBOUND_QUEUE_CAPACITY", 128_usize)?,
            },
            room_token_hmac_key: room_key,
            resume_token_hmac_key: resume_key,
            websocket_auth_timeout: std::time::Duration::from_secs(env_parse(
                "WS_AUTH_TIMEOUT_SECONDS",
                10_u64,
            )?),
            websocket_heartbeat_interval: std::time::Duration::from_secs(env_parse(
                "WS_HEARTBEAT_INTERVAL_SECONDS",
                15_u64,
            )?),
            websocket_heartbeat_timeout: std::time::Duration::from_secs(env_parse(
                "WS_HEARTBEAT_TIMEOUT_SECONDS",
                10_u64,
            )?),
            websocket_max_message_bytes: env_parse("WS_MAX_MESSAGE_BYTES", 262_144_usize)?,
            sdp_max_bytes: env_parse("SDP_MAX_BYTES", 131_072_usize)?,
            ice_candidate_max_bytes: env_parse("ICE_CANDIDATE_MAX_BYTES", 4_096_usize)?,
            room_creation_rate_limit: env_parse("ROOM_CREATION_RATE_LIMIT", 10_u32)?,
            websocket_connection_rate_limit: env_parse("JOIN_RATE_LIMIT", 60_u32)?,
            auth_rate_limit: env_parse("AUTH_RATE_LIMIT", DEFAULT_AUTH_RATE_LIMIT)?,
            signal_rate_limit,
            group_command_rate_limit: group_budget(
                &env_string("GROUP_COMMAND_RATE_LIMIT", ""),
                signal_rate_limit,
            )?,
            turn: TurnConfig {
                urls: turn_urls,
                shared_secret: turn_secret,
                credential_ttl: seconds(
                    env_parse("TURN_CREDENTIAL_TTL_SECONDS", 3_600_u64)?,
                    "TURN_CREDENTIAL_TTL_SECONDS",
                )?,
            },
        };
        config.validate()?;
        Ok(config)
    }

    /// Every `host[:port]` this server answers to for identity challenges:
    /// the public base URL's authority plus each allowed origin's. Clients
    /// bind their challenge signatures to the host they dialed (see
    /// [`clarity_protocol::identity_challenge_payload`]), so a signature
    /// bound to any other server's host never verifies here.
    #[must_use]
    pub fn identity_hosts(&self) -> Vec<String> {
        let mut hosts = Vec::new();
        let mut push = |host: Option<String>| {
            if let Some(host) = host
                && !hosts.contains(&host)
            {
                hosts.push(host);
            }
        };
        push(url_authority(&self.public_base_url));
        for origin in &self.allowed_origins {
            push(Url::parse(origin).ok().as_ref().and_then(url_authority));
        }
        hosts
    }

    fn validate(&self) -> Result<()> {
        if [
            self.room_creation_rate_limit,
            self.websocket_connection_rate_limit,
            self.auth_rate_limit,
            self.signal_rate_limit,
            self.group_command_rate_limit,
        ]
        .contains(&0)
        {
            bail!("Room, join, authentication, group and signal rate limits must be positive");
        }
        if !self.room_actor.presenter_resume_grace.is_positive()
            || !self.room_actor.viewer_resume_grace.is_positive()
        {
            bail!("Presenter and viewer resume grace must be positive");
        }
        if self.environment == Environment::Production {
            let mut secrets = HashSet::new();
            for secret in [
                &self.room_token_hmac_key,
                &self.resume_token_hmac_key,
                &self.turn.shared_secret,
            ] {
                let value = secret.expose_secret();
                if value.starts_with("REPLACE_WITH")
                    || value.trim().len() < 32
                    || !secrets.insert(value)
                {
                    bail!(
                        "Production secrets must be distinct and must replace all example values"
                    );
                }
            }
            for origin in &self.allowed_origins {
                let parsed = Url::parse(origin).context("invalid ALLOWED_ORIGINS entry")?;
                if parsed.scheme() != "https" || parsed.origin().ascii_serialization() != *origin {
                    bail!("ALLOWED_ORIGINS must contain exact HTTPS origins in production");
                }
            }
        }
        if !(1..=tokio::sync::Semaphore::MAX_PERMITS).contains(&self.room_actor.outbound_capacity)
            || self.room_actor.maximum_pending_viewers == 0
            || !self.room_actor.pending_viewer_ttl.is_positive()
            || !self.turn.credential_ttl.is_positive()
            || self.websocket_max_message_bytes == 0
            || self.sdp_max_bytes == 0
            || self.ice_candidate_max_bytes == 0
        {
            bail!(
                "Queue capacities, pending limits, credential TTL and message limits must be positive and supported"
            );
        }
        if !(1..=tokio::sync::Semaphore::MAX_PERMITS)
            .contains(&self.room_actor.maximum_unclaimed_rooms)
        {
            bail!("MAX_UNCLAIMED_ROOMS must be positive and fit the semaphore budget");
        }
        if self.room_actor.maximum_rooms == 0 || !self.room_actor.unclaimed_room_ttl.is_positive() {
            bail!("MAX_ROOMS and UNCLAIMED_ROOM_TTL_SECONDS must be positive");
        }
        if self.allowed_origins.is_empty() {
            bail!("ALLOWED_ORIGINS must include at least one exact origin");
        }
        if self.trusted_proxy_hops > 16 {
            bail!("TRUSTED_PROXY_HOPS must be no greater than 16");
        }
        for (name, secret) in [
            ("ROOM_TOKEN_HMAC_KEY", &self.room_token_hmac_key),
            ("RESUME_TOKEN_HMAC_KEY", &self.resume_token_hmac_key),
            ("TURN_SHARED_SECRET", &self.turn.shared_secret),
        ] {
            if secret.expose_secret().len() < 32 {
                bail!("{name} must contain at least 32 characters");
            }
        }
        for interval in [
            self.websocket_auth_timeout,
            self.websocket_heartbeat_interval,
            self.websocket_heartbeat_timeout,
        ] {
            if interval.is_zero() || interval.as_secs() > 86400 {
                bail!(
                    "WebSocket timeout and heartbeat settings must be between 1 and 86400 seconds"
                );
            }
        }
        Ok(())
    }
}

/// The URL's `host[:port]`, with default ports omitted — the same
/// canonicalization clients apply to the URL they dialed.
fn url_authority(url: &Url) -> Option<String> {
    url.host_str().map(|host| match url.port() {
        Some(port) => format!("{host}:{port}"),
        None => host.to_owned(),
    })
}

fn group_budget(raw: &str, fallback: u32) -> Result<u32> {
    if raw.is_empty() {
        return Ok(fallback);
    }
    raw.parse::<std::num::NonZeroU32>()
        .map(std::num::NonZeroU32::get)
        .context("GROUP_COMMAND_RATE_LIMIT must be a positive integer")
}

fn env_string(name: &str, default: &str) -> String {
    env::var(name).unwrap_or_else(|_| default.to_owned())
}

fn env_parse<T>(name: &str, default: T) -> Result<T>
where
    T: std::str::FromStr + std::fmt::Display,
    T::Err: std::error::Error + Send + Sync + 'static,
{
    env::var(name)
        .unwrap_or_else(|_| default.to_string())
        .parse()
        .with_context(|| format!("{name} has an invalid value"))
}

fn secret_env(
    name: &str,
    environment: Environment,
    development_default: &str,
) -> Result<SecretString> {
    match env::var(name) {
        Ok(value) => Ok(SecretString::from(value)),
        Err(_) if environment == Environment::Development => {
            Ok(SecretString::from(development_default.to_owned()))
        }
        Err(_) => bail!("{name} is required in production"),
    }
}

fn seconds(value: u64, name: &str) -> Result<Duration> {
    if value > 31_536_000 {
        bail!("{name} exceeds the one-year duration limit");
    }
    let value = i64::try_from(value).with_context(|| format!("{name} is too large"))?;
    Ok(Duration::seconds(value))
}

fn tls_enabled(cert: &str, key: &str) -> Result<bool> {
    match (cert.is_empty(), key.is_empty()) {
        (true, true) => Ok(false),
        (false, false) => Ok(true),
        _ => bail!("Set both TURN_TLS_CERT_PATH and TURN_TLS_KEY_PATH or leave both empty"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn group_budget_defaults_to_existing_signal_limit_and_rejects_invalid_overrides() {
        assert_eq!(group_budget("", 121).unwrap(), 121);
        assert_eq!(group_budget("600", 240).unwrap(), 600);
        for value in ["0", "-1", "x", "4294967296"] {
            assert!(group_budget(value, 240).is_err());
        }
    }

    #[test]
    fn advertise_turns_only_with_complete_certificate_configuration() {
        assert!(!tls_enabled("", "").unwrap());
        assert!(tls_enabled("cert", "key").unwrap());
        assert!(tls_enabled("cert", "").is_err());
        assert!(tls_enabled("", "key").is_err());
    }
}
