use std::{net::SocketAddr, sync::Arc};

use anyhow::Context;
use axum::{
    Json, Router,
    body::Body,
    extract::{ConnectInfo, Request, State, rejection::JsonRejection},
    http::{HeaderMap, HeaderValue, StatusCode, Uri, header},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use clarity_core::{
    DEFAULT_APPROVAL_VIEWERS, DEFAULT_PUBLIC_VIEWERS, PresenceRegistry, RoomEvent, RoomRegistry,
    SecretDigestService, SystemClock, TurnCredentialService, secret_as_str,
};
use clarity_protocol::{
    ApiError, CreateRoomRequest, CreateRoomResponse, ErrorCode, PROTOCOL_VERSION, RoomAccessPolicy,
};
use rust_embed::RustEmbed;
use serde_json::json;
use time::Duration;
use tower_http::{
    catch_panic::CatchPanicLayer,
    classify::{
        ClassifiedResponse, ClassifyResponse, NeverClassifyEos, ServerErrorsAsFailures,
        ServerErrorsFailureClass, SharedClassifier,
    },
    compression::CompressionLayer,
    limit::RequestBodyLimitLayer,
    request_id::{MakeRequestUuid, PropagateRequestIdLayer, SetRequestIdLayer},
    set_header::SetResponseHeaderLayer,
    trace::TraceLayer,
};
use uuid::Uuid;

use crate::{
    AppConfig, client_ip::client_ip, config::Environment, rate_limit::RateLimitService, ws,
};

#[derive(Clone)]
pub struct AppState {
    pub config: Arc<AppConfig>,
    pub registry: RoomRegistry,
    pub presence: PresenceRegistry,
    pub turn: Arc<TurnCredentialService>,
    pub rate_limits: RateLimitService,
    pub lifecycle: crate::lifecycle::Lifecycle,
    pub sockets: crate::limits::SocketLimits,
    pub metrics: crate::metrics::Metrics,
    pub playback_reports: bool,
    pub(crate) groups: Option<crate::groups::Groups>,
    stop_room_events: tokio::sync::watch::Sender<()>,
}

impl std::fmt::Debug for AppState {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("AppState")
            .field("config", &self.config)
            .finish_non_exhaustive()
    }
}

impl AppState {
    /// Opt into durable groups with one designated group creator.
    pub fn with_groups(
        mut self,
        path: &std::path::Path,
        creator: [u8; 32],
    ) -> anyhow::Result<Self> {
        self.groups = Some(crate::groups::Groups::open(
            path,
            creator,
            self.presence.clone(),
            None,
        )?);
        Ok(self)
    }

    /// Let the groups search and show GIFs. `setting` is what GROUPS_GIFS holds.
    pub fn with_gifs(mut self, setting: &str) -> anyhow::Result<Self> {
        let groups = self.groups.as_mut().context("GIFs need groups")?;
        groups.gifs = crate::gifs::Gifs::new(setting.as_ref())?;
        Ok(self)
    }

    /// Called after room actors and socket readers have ended. Drain the
    /// remaining room events before shutting down their presence consumer.
    pub async fn shutdown_presence(&self) {
        self.stop_room_events.send_replace(());
        self.stop_room_events.closed().await;
        if let Some(groups) = &self.groups {
            groups.shutdown().await;
        }
        self.presence.shutdown().await;
    }

    #[must_use]
    pub fn new(config: AppConfig) -> Self {
        let state = Self::starting(config, Default::default());
        state.lifecycle.ready();
        state
    }

    pub fn try_new(config: AppConfig) -> anyhow::Result<Self> {
        let mut state = Self::starting(config, crate::limits::LimitConfig::from_env()?);
        state.groups = crate::groups::Groups::from_env(state.presence.clone(), state.turn.clone())?;
        state.playback_reports = std::env::var("VITE_PLAYBACK_METRICS").as_deref() == Ok("true");
        Ok(state)
    }

    fn starting(config: AppConfig, limits: crate::limits::LimitConfig) -> Self {
        let secrets = Arc::new(SecretDigestService::new(
            config.room_token_hmac_key.clone(),
            config.resume_token_hmac_key.clone(),
        ));
        // Room actors report viewer-count/sharing/close changes on this
        // channel; a forwarder task reflects them into friend presence.
        let (room_events, mut room_events_rx) = tokio::sync::mpsc::channel::<RoomEvent>(256);
        let registry =
            RoomRegistry::new(secrets, config.room_actor.clone()).with_events(room_events);
        let presence =
            PresenceRegistry::with_history_limit(Arc::new(SystemClock), limits.presence_history);
        let presence_sink = presence.clone();
        let metrics = crate::metrics::Metrics::default();
        let room_metrics = metrics.clone();
        let (stop_room_events, mut stop) = tokio::sync::watch::channel(());
        tokio::spawn(async move {
            loop {
                let event = tokio::select! {
                    _ = stop.changed(), if !room_events_rx.is_closed() => {
                        room_events_rx.close();
                        continue;
                    }
                    event = room_events_rx.recv() => match event {
                        Some(event) => event,
                        None => break,
                    },
                };
                let result = match event {
                    RoomEvent::Updated {
                        room_id,
                        approved_viewers,
                        sharing_state,
                    } => {
                        presence_sink
                            .room_updated(room_id, approved_viewers, sharing_state)
                            .await
                    }
                    RoomEvent::Closed { room_id, expired } => {
                        room_metrics.room_ended(expired);
                        presence_sink.room_closed(room_id).await
                    }
                };
                if result.is_err() {
                    break;
                }
            }
        });
        let turn = Arc::new(TurnCredentialService::new(config.turn.clone()));
        Self {
            config: Arc::new(config),
            registry,
            presence,
            turn,
            rate_limits: RateLimitService::with_key_limit(limits.rate_limit_keys),
            lifecycle: crate::lifecycle::Lifecycle::new(),
            sockets: crate::limits::SocketLimits::new(&limits),
            metrics,
            playback_reports: false,
            groups: None,
            stop_room_events,
        }
    }
}

#[derive(RustEmbed)]
#[folder = "../../web/dist/"]
struct FrontendAssets;

pub fn build_router(state: AppState) -> Router {
    let voice_enabled = state.groups.as_ref().is_some_and(|g| g.voice.is_some());
    let records = voice_enabled || state.groups.as_ref().is_some_and(|g| g.takes_media());
    let maximum_body = state.config.websocket_max_message_bytes;
    let production = state.config.environment == Environment::Production;
    let metrics = state.metrics.clone();
    let mut router = Router::new()
        .route("/healthz", get(health))
        .route("/readyz", get(ready))
        .route("/api/v1/rooms", post(create_room))
        .route("/api/v1/ws", get(ws::upgrade))
        .route("/api/v1/presence", get(crate::presence_ws::upgrade));
    if state.groups.is_some() {
        use crate::groups::invitation;
        router = router
            .route("/api/v1/groups", get(crate::groups::upgrade))
            .route(
                "/api/v1/groups/invitation",
                post(invitation::preview).layer(axum::extract::DefaultBodyLimit::max(
                    invitation::MAX_BODY_BYTES,
                )),
            );
        if let Some(gifs) = state.groups.as_ref().and_then(|g| g.gifs.clone()) {
            router = router.merge(crate::gifs::routes(gifs));
        }
        if voice_enabled {
            router = router
                .route(
                    "/api/v1/voice/peers",
                    get(crate::groups::peer_socket::upgrade),
                )
                .route(
                    "/api/v1/voice/screens",
                    get(crate::groups::screen_socket::upgrade),
                )
                .route(
                    "/api/v1/voice/rtc",
                    get(crate::groups::voice_proxy::upgrade),
                )
                .route(
                    "/api/v1/voice/rtc/v1",
                    get(crate::groups::voice_proxy::upgrade),
                );
        }
    }
    if state.playback_reports {
        router = router.route(
            "/api/v1/playback",
            post(crate::metrics::playback).layer(axum::extract::DefaultBodyLimit::max(32)),
        );
    }
    let mut router = router
        .route_layer(axum::middleware::map_response(move |response: Response| {
            metrics.response(response.status().as_u16());
            std::future::ready(response)
        }))
        .fallback(spa_fallback)
        .with_state(state)
        .layer(PropagateRequestIdLayer::x_request_id())
        .layer(SetRequestIdLayer::new(header::HeaderName::from_static("x-request-id"), MakeRequestUuid))
        .layer(RequestBodyLimitLayer::new(maximum_body))
        .layer(CompressionLayer::new())
        .layer(CatchPanicLayer::new())
        .layer(TraceLayer::new(SharedClassifier::new(Unreported)).make_span_with(|request: &Request| {
            tracing::debug_span!("http", method = %request.method())
        }))
        .layer(SetResponseHeaderLayer::if_not_present(
            header::X_CONTENT_TYPE_OPTIONS,
            HeaderValue::from_static("nosniff"),
        ))
        .layer(SetResponseHeaderLayer::if_not_present(
            header::REFERRER_POLICY,
            HeaderValue::from_static("no-referrer"),
        ))
        .layer(SetResponseHeaderLayer::if_not_present(
            header::HeaderName::from_static("permissions-policy"),
            HeaderValue::from_static(if records { "camera=(), microphone=(self), display-capture=(self)" }else{ "camera=(), microphone=(), display-capture=(self)" }),
        ))
        .layer(SetResponseHeaderLayer::if_not_present(
            header::CONTENT_SECURITY_POLICY,
            HeaderValue::from_static("default-src 'self'; base-uri 'none'; frame-ancestors 'none'; object-src 'none'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; media-src 'self' blob:; connect-src 'self' ws: wss:; form-action 'self'"),
        ));
    if production {
        router = router.layer(SetResponseHeaderLayer::if_not_present(
            header::STRICT_TRANSPORT_SECURITY,
            HeaderValue::from_static("max-age=31536000; includeSubDomains"),
        ));
    }
    router
}

/// On a response, says that its route tells the operator about failures.
#[derive(Clone)]
pub(crate) struct Reported;

/// Every other server error is a line in the log.
#[derive(Clone)]
struct Unreported;

impl ClassifyResponse for Unreported {
    type FailureClass = ServerErrorsFailureClass;
    type ClassifyEos = NeverClassifyEos<ServerErrorsFailureClass>;

    fn classify_response<B>(
        self,
        response: &http::Response<B>,
    ) -> ClassifiedResponse<Self::FailureClass, Self::ClassifyEos> {
        if response.extensions().get::<Reported>().is_some() {
            return ClassifiedResponse::Ready(Ok(()));
        }
        ServerErrorsAsFailures::new().classify_response(response)
    }

    fn classify_error<E: std::fmt::Display + 'static>(self, error: &E) -> Self::FailureClass {
        ServerErrorsAsFailures::new().classify_error(error)
    }
}

async fn health() -> impl IntoResponse {
    (StatusCode::OK, Json(json!({ "status": "alive" })))
}

async fn ready(State(state): State<AppState>) -> impl IntoResponse {
    let phase = state.lifecycle.phase();
    let status = if phase == crate::lifecycle::Phase::Ready {
        StatusCode::OK
    } else {
        StatusCode::SERVICE_UNAVAILABLE
    };
    (status, Json(json!({ "status": phase.label() })))
}

async fn create_room(
    State(state): State<AppState>,
    ConnectInfo(remote): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    request: Result<Json<CreateRoomRequest>, JsonRejection>,
) -> Result<impl IntoResponse, AppError> {
    validate_origin(&state.config, &headers)?;
    let client_ip = client_ip(remote, &headers, state.config.trusted_proxy_hops);
    if !state.rate_limits.check(
        "room-create",
        &client_ip.to_string(),
        state.config.room_creation_rate_limit,
    ) {
        return Err(AppError::new(
            StatusCode::TOO_MANY_REQUESTS,
            ErrorCode::RateLimited,
            "Too many room creation attempts.",
        ));
    }
    let Json(request) = request.map_err(|_| {
        AppError::new(
            StatusCode::BAD_REQUEST,
            ErrorCode::InvalidMessage,
            "The room request is malformed.",
        )
    })?;
    let access_policy = request.access_policy.unwrap_or(RoomAccessPolicy::Public);
    let allowed_friend_codes = validate_friend_codes(access_policy, request.allowed_friend_codes)?;
    let maximum_viewers = request.maximum_viewers.unwrap_or(match access_policy {
        RoomAccessPolicy::Public | RoomAccessPolicy::FriendsOnly => DEFAULT_PUBLIC_VIEWERS,
        RoomAccessPolicy::ApprovalRequired => DEFAULT_APPROVAL_VIEWERS,
    });
    let ttl = request
        .expires_in_seconds
        .map_or(state.config.default_room_ttl, |seconds| {
            Duration::seconds(i64::from(seconds))
        });
    if ttl <= Duration::ZERO || ttl > state.config.maximum_room_ttl {
        return Err(AppError::new(
            StatusCode::BAD_REQUEST,
            ErrorCode::InvalidMessage,
            "Room lifetime is outside the permitted range.",
        ));
    }
    let _admission = state.lifecycle.admit().await.ok_or_else(|| {
        AppError::new(
            StatusCode::SERVICE_UNAVAILABLE,
            ErrorCode::RateLimited,
            "Server maintenance in progress. Try again later.",
        )
    })?;
    let created = state
        .registry
        .create_room(maximum_viewers, ttl, access_policy, allowed_friend_codes)
        .await
        .map_err(AppError::from_domain)?;
    let mut viewer_url = state
        .config
        .public_base_url
        .join(&format!("r/{}", created.room_id))
        .map_err(|_| AppError::internal())?;
    match created.access_policy {
        RoomAccessPolicy::Public => {
            viewer_url.query_pairs_mut().append_pair("access", "public");
        }
        RoomAccessPolicy::FriendsOnly => {
            viewer_url
                .query_pairs_mut()
                .append_pair("access", "friends");
        }
        RoomAccessPolicy::ApprovalRequired => {}
    }
    viewer_url.set_fragment(Some(secret_as_str(&created.viewer_secret)));
    let response = CreateRoomResponse {
        protocol_version: PROTOCOL_VERSION,
        presenter_path: format!("/present/{}", created.room_id),
        presenter_secret: secret_as_str(&created.presenter_secret).to_owned(),
        viewer_url: viewer_url.to_string(),
        room_id: created.room_id,
        expires_at: created
            .expires_at
            .format(&time::format_description::well_known::Rfc3339)
            .map_err(|_| AppError::internal())?,
        maximum_viewers: created.maximum_viewers,
        access_policy: created.access_policy,
    };
    Ok((
        StatusCode::CREATED,
        [(header::CACHE_CONTROL, HeaderValue::from_static("no-store"))],
        Json(response),
    ))
}

/// The most friend codes a friends-only room may allowlist.
const MAXIMUM_ALLOWED_FRIEND_CODES: usize = 64;

/// Normalizes the allowlist for a friends-only room. Rejects a missing or
/// empty list, any malformed code, and lists past the size bound; policies
/// other than `FriendsOnly` never carry an allowlist.
fn validate_friend_codes(
    access_policy: RoomAccessPolicy,
    allowed_friend_codes: Option<Vec<String>>,
) -> Result<Vec<String>, AppError> {
    if access_policy != RoomAccessPolicy::FriendsOnly {
        return Ok(Vec::new());
    }
    let codes = allowed_friend_codes.unwrap_or_default();
    if codes.is_empty() || codes.len() > MAXIMUM_ALLOWED_FRIEND_CODES {
        return Err(AppError::new(
            StatusCode::BAD_REQUEST,
            ErrorCode::InvalidMessage,
            "A friends-only room needs between one and sixty-four friend codes.",
        ));
    }
    codes
        .iter()
        .map(|code| {
            clarity_protocol::code::normalize(code).ok_or_else(|| {
                AppError::new(
                    StatusCode::BAD_REQUEST,
                    ErrorCode::InvalidMessage,
                    "An allowed friend code is not a valid code.",
                )
            })
        })
        .collect()
}

pub fn validate_origin(config: &AppConfig, headers: &HeaderMap) -> Result<(), AppError> {
    let origin = headers
        .get(header::ORIGIN)
        .and_then(|value| value.to_str().ok())
        .ok_or_else(|| {
            AppError::new(
                StatusCode::FORBIDDEN,
                ErrorCode::OriginRejected,
                "A permitted Origin header is required.",
            )
        })?;
    if config.allowed_origins.contains(origin) {
        Ok(())
    } else {
        Err(AppError::new(
            StatusCode::FORBIDDEN,
            ErrorCode::OriginRejected,
            "The request origin is not permitted.",
        ))
    }
}

async fn spa_fallback(State(_state): State<AppState>, uri: Uri, request: Request) -> Response {
    if uri.path().starts_with("/api/") {
        return AppError::new(
            StatusCode::NOT_FOUND,
            ErrorCode::InvalidMessage,
            "API route not found.",
        )
        .into_response();
    }
    if request.method() != axum::http::Method::GET && request.method() != axum::http::Method::HEAD {
        return StatusCode::METHOD_NOT_ALLOWED.into_response();
    }
    let path = uri.path().trim_start_matches('/');
    if path.starts_with("assets/") {
        return embedded_response(path, true)
            .unwrap_or_else(|| StatusCode::NOT_FOUND.into_response());
    }
    // Keep direct navigation in sync with web/src/app/router.tsx.
    let valid_spa_path = matches!(
        path.trim_end_matches('/'),
        "" | "welcome" | "onboarding" | "friends" | "settings" | "groups" | "join" | "link"
    ) || ["settings/", "present/", "r/"]
        .iter()
        .any(|parent| path.starts_with(parent));
    if !valid_spa_path {
        return StatusCode::NOT_FOUND.into_response();
    }
    embedded_response("index.html", false).unwrap_or_else(|| {
        AppError::new(
            StatusCode::SERVICE_UNAVAILABLE,
            ErrorCode::Internal,
            "Frontend assets are not available in this build.",
        )
        .into_response()
    })
}

fn embedded_response(path: &str, immutable: bool) -> Option<Response> {
    let asset = FrontendAssets::get(path)?;
    let content_type = mime_guess::from_path(path).first_or_octet_stream();
    let cache = if immutable {
        "public, max-age=31536000, immutable"
    } else {
        "no-cache"
    };
    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, content_type.as_ref())
        .header(header::CACHE_CONTROL, cache)
        .body(Body::from(asset.data.into_owned()))
        .ok()
}

#[derive(Debug)]
pub struct AppError {
    status: StatusCode,
    body: ApiError,
}

impl AppError {
    pub fn new(status: StatusCode, code: ErrorCode, message: &str) -> Self {
        Self {
            status,
            body: ApiError {
                protocol_version: PROTOCOL_VERSION,
                code,
                message: message.to_owned(),
                request_id: Some(Uuid::new_v4().to_string()),
            },
        }
    }

    pub fn from_domain(error: clarity_core::DomainError) -> Self {
        let status = match error {
            clarity_core::DomainError::RoomCapacityReached => StatusCode::SERVICE_UNAVAILABLE,
            clarity_core::DomainError::InvalidCapacity => StatusCode::BAD_REQUEST,
            clarity_core::DomainError::RoomNotFound => StatusCode::NOT_FOUND,
            clarity_core::DomainError::RoomFull
            | clarity_core::DomainError::PendingViewerLimitReached => StatusCode::CONFLICT,
            clarity_core::DomainError::AuthenticationFailed
            | clarity_core::DomainError::AuthorizationDenied => StatusCode::FORBIDDEN,
            clarity_core::DomainError::RoomExpired | clarity_core::DomainError::RoomClosed => {
                StatusCode::GONE
            }
            clarity_core::DomainError::MessageTooLarge => StatusCode::PAYLOAD_TOO_LARGE,
            _ => StatusCode::BAD_REQUEST,
        };
        Self::new(status, error.code(), &error.to_string())
    }

    pub fn internal() -> Self {
        Self::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            ErrorCode::Internal,
            "The server could not complete the request.",
        )
    }
}

impl IntoResponse for AppError {
    fn into_response(self) -> Response {
        (
            self.status,
            [(header::CACHE_CONTROL, HeaderValue::from_static("no-store"))],
            Json(self.body),
        )
            .into_response()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn api_errors_are_json_and_never_cacheable() {
        let response = AppError::new(StatusCode::BAD_REQUEST, ErrorCode::InvalidMessage, "bad")
            .into_response();
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
        assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
        assert_eq!(response.headers()[header::CONTENT_TYPE], "application/json");
    }
}
