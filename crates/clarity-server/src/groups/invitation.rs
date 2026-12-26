//! Where a link into a group leads, for somebody who did not join yet.
use super::{Groups, Job};
use crate::{
    AppState,
    app::{AppError, validate_origin},
    client_ip::client_ip,
};
use axum::{
    Json,
    extract::{ConnectInfo, State, rejection::JsonRejection},
    http::{HeaderMap, StatusCode, header},
    response::IntoResponse,
};
use clarity_protocol::{ErrorCode, GroupError, InvitationPreview, InvitationRequest};
use std::net::SocketAddr;
use tokio::sync::oneshot;

/// Room for a code and the JSON around it.
pub(crate) const MAX_BODY_BYTES: usize = 256;

/// Needs no identity, only a code that works. Every other code gets the same
/// answer, whatever is wrong with it.
pub(crate) async fn preview(
    State(state): State<AppState>,
    ConnectInfo(remote): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    request: Result<Json<InvitationRequest>, JsonRejection>,
) -> Result<impl IntoResponse, AppError> {
    validate_origin(&state.config, &headers)?;
    let ip = client_ip(remote, &headers, state.config.trusted_proxy_hops).to_string();
    let limit = state.config.auth_rate_limit;
    if !state.rate_limits.check("group-invitation", &ip, limit) {
        return Err(AppError::new(
            StatusCode::TOO_MANY_REQUESTS,
            ErrorCode::RateLimited,
            "Too many invitations were opened from this address.",
        ));
    }
    let Json(request) = request.map_err(|_| {
        AppError::new(
            StatusCode::BAD_REQUEST,
            ErrorCode::InvalidMessage,
            "The invitation request is malformed.",
        )
    })?;
    let groups = state.groups.as_ref().ok_or_else(AppError::internal)?;
    let preview = groups.preview(request.code).await.map_err(|error| {
        if error == GroupError::InvalidInvite {
            return AppError::new(
                StatusCode::NOT_FOUND,
                ErrorCode::InvitationNotFound,
                "This invitation does not work.",
            );
        }
        AppError::new(
            StatusCode::SERVICE_UNAVAILABLE,
            ErrorCode::Internal,
            "The groups are not available right now.",
        )
    })?;
    Ok(([(header::CACHE_CONTROL, "no-store")], Json(preview)))
}

impl Groups {
    async fn preview(&self, code: String) -> Result<InvitationPreview, GroupError> {
        let (response, result) = oneshot::channel();
        self.submit(Job::Preview { code, response }, result).await
    }
}
