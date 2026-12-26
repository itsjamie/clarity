use std::time::Duration;

use clarity_protocol::{
    ApiError, ClientMessage, CreateRoomRequest, CreateRoomResponse, PROTOCOL_VERSION,
    RoomAccessPolicy, ServerMessage,
};
use secrecy::SecretString;
use url::Url;

use crate::signaling::{SignalingClient, SignalingEvent, new_request_id};

#[derive(Debug, Clone)]
pub struct RoomOptions {
    pub maximum_viewers: u8,
    pub expires_in_seconds: u32,
    pub access_policy: RoomAccessPolicy,
    /// Friend codes permitted to join. Required non-empty when
    /// `access_policy` is [`RoomAccessPolicy::FriendsOnly`]; ignored
    /// otherwise.
    pub allowed_friend_codes: Vec<String>,
}

/// Connection endpoints derived from a Clarity server's base URL: the
/// signaling WebSocket and the origin the server allowlists.
pub struct ServerEndpoints {
    pub signaling_url: String,
    pub origin: String,
}

#[derive(Debug, thiserror::Error)]
pub enum RoomError {
    #[error("the server URL must be an http or https address")]
    InvalidServer,
    #[error("the server could not be reached: {0}")]
    Unreachable(String),
    #[error("the server declined to create a room: {0}")]
    Declined(String),
}

pub fn server_endpoints(server: &Url) -> Result<ServerEndpoints, RoomError> {
    let ws_scheme = match server.scheme() {
        "https" => "wss",
        "http" => "ws",
        _ => return Err(RoomError::InvalidServer),
    };
    let host = server.host_str().ok_or(RoomError::InvalidServer)?;
    let authority = match server.port() {
        Some(port) => format!("{host}:{port}"),
        None => host.to_owned(),
    };
    Ok(ServerEndpoints {
        signaling_url: format!("{ws_scheme}://{authority}/api/v1/ws"),
        origin: format!("{}://{authority}", server.scheme()),
    })
}

/// Creates an expiring room, authenticating the request with the server's own
/// origin the same way the web client does.
pub async fn create_room(
    server: &Url,
    options: RoomOptions,
) -> Result<CreateRoomResponse, RoomError> {
    let endpoints = server_endpoints(server)?;
    let url = server
        .join("api/v1/rooms")
        .map_err(|_| RoomError::InvalidServer)?;
    let response = reqwest::Client::new()
        .post(url)
        .header("Origin", &endpoints.origin)
        .json(&CreateRoomRequest {
            maximum_viewers: Some(options.maximum_viewers),
            expires_in_seconds: Some(options.expires_in_seconds),
            access_policy: Some(options.access_policy),
            allowed_friend_codes: if options.allowed_friend_codes.is_empty() {
                None
            } else {
                Some(options.allowed_friend_codes)
            },
        })
        .send()
        .await
        .map_err(|error| RoomError::Unreachable(error.to_string()))?;
    if !response.status().is_success() {
        let status = response.status();
        let message = response
            .json::<ApiError>()
            .await
            .map(|error| error.message)
            .unwrap_or_else(|_| format!("HTTP {status}"));
        return Err(RoomError::Declined(message));
    }
    response
        .json::<CreateRoomResponse>()
        .await
        .map_err(|error| RoomError::Unreachable(error.to_string()))
}

/// Closes a room that no session of its presenter runs any more. One that the
/// server doesn't know any more is as good as closed. While the server can't
/// be reached this goes on trying for as long as it `stays` open without that.
pub async fn close_room(
    server: &Url,
    room_id: String,
    presenter_secret: &SecretString,
    stays: Duration,
) -> Result<(), RoomError> {
    let endpoints = server_endpoints(server)?;
    let (signaling, mut events) =
        SignalingClient::connect_presenter(endpoints, room_id, presenter_secret);
    // It waits there until the server has let this connection in.
    signaling.send(ClientMessage::RoomClose {
        protocol_version: PROTOCOL_VERSION,
        request_id: new_request_id(),
    });
    let over = async {
        while let Some(event) = events.recv().await {
            if let SignalingEvent::Message(message) = event
                && matches!(
                    *message,
                    ServerMessage::RoomClosed { .. }
                        | ServerMessage::RoomExpired { .. }
                        | ServerMessage::AuthFailed { .. }
                )
            {
                break;
            }
        }
    };
    let over = tokio::time::timeout(stays, over).await;
    signaling.disconnect(false);
    over.map_err(|_| RoomError::Unreachable("no answer in time".to_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn derives_signaling_endpoints_from_the_server_url() {
        let endpoints = server_endpoints(&Url::parse("http://127.0.0.1:3000").unwrap()).unwrap();
        assert_eq!(endpoints.signaling_url, "ws://127.0.0.1:3000/api/v1/ws");
        assert_eq!(endpoints.origin, "http://127.0.0.1:3000");

        let endpoints =
            server_endpoints(&Url::parse("https://share.example.com").unwrap()).unwrap();
        assert_eq!(endpoints.signaling_url, "wss://share.example.com/api/v1/ws");
        assert_eq!(endpoints.origin, "https://share.example.com");

        assert!(matches!(
            server_endpoints(&Url::parse("ftp://example.com").unwrap()),
            Err(RoomError::InvalidServer)
        ));
    }
}
