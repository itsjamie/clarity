//! The public voice endpoint terminates both WebSockets. Never forward
//! client headers, log handshake errors (they may contain a JWT), or expose
//! the SFU's RPC routes. The group lease controls the entire socket lifetime.
use crate::{
    AppConfig, AppState,
    app::{AppError, validate_origin},
    client_ip::client_ip,
    rate_limit::SessionRateLimiter,
};
use axum::{
    extract::{
        ConnectInfo, State, WebSocketUpgrade,
        ws::{Message, WebSocket},
    },
    http::{HeaderMap, StatusCode, Uri},
    response::Response,
};
use clarity_protocol::ErrorCode;
use futures_util::{SinkExt, StreamExt};
use std::net::SocketAddr;
use tokio::time::{Instant, interval, sleep_until, timeout};
use tokio_tungstenite::{
    connect_async_with_config,
    tungstenite::{Message as Signal, protocol::WebSocketConfig},
};
use tracing::instrument::WithSubscriber;
use url::{Url, form_urlencoded};

#[path = "screen_audience.rs"]
mod screen_audience;
pub(super) use screen_audience::Audiences;
use screen_audience::{Feed, Publication};

const MAX_QUERY: usize = 16 * 1024;

// Both SDK formats put the token outside the (possibly compressed) join
// request. Construct the upstream query from the same token we authorize.
fn destination(uri: &Uri, address: SocketAddr) -> Option<(String, Url)> {
    let path = match uri.path() {
        "/api/v1/voice/rtc" => "/rtc",
        "/api/v1/voice/rtc/v1" => "/rtc/v1",
        _ => return None,
    };
    let query = uri.query()?;
    if !address.ip().is_loopback() || address.port() == 0 || query.len() > MAX_QUERY {
        return None;
    }
    let mut url = Url::parse(&format!("ws://{address}{path}")).ok()?;
    let mut token = None;
    let mut join = None;
    for (key, value) in form_urlencoded::parse(query.as_bytes()) {
        match key.as_ref() {
            "access_token" => {
                if token.is_some()
                    || value.is_empty()
                    || value.len() > 4096
                    || !value
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b".-_".contains(&b))
                {
                    return None;
                }
                token = Some(value.into_owned());
            }
            "join_request" => {
                if join.is_some() || path != "/rtc/v1" || !valid_join(&value) {
                    return None;
                }
                join = Some(value);
            }
            "reconnect" | "sid" => return None,
            "protocol" | "client_protocol" | "auto_subscribe" if path == "/rtc" => {
                if value.parse::<u16>().is_err() || url.query_pairs().any(|(k, _)| k == key) {
                    return None;
                }
                url.query_pairs_mut().append_pair(&key, &value);
            }
            _ => {}
        }
    }
    if path == "/rtc/v1" {
        url.query_pairs_mut().append_pair("join_request", &join?);
    }
    let token = token?;
    url.query_pairs_mut().append_pair("access_token", &token);
    Some((token, url))
}

fn valid_join(value: &str) -> bool {
    use base64::{Engine as _, engine::general_purpose::URL_SAFE};
    !value.is_empty() && URL_SAFE.decode(value).is_ok()
}

// Only the opt-in native publisher accepts Clarity text frames. Never
// forward this option to the SFU or alter the SDK's /rtc/v1 framing.
fn wants_audience(uri: &Uri) -> bool {
    uri.path() == "/api/v1/voice/rtc"
        && uri.query().is_some_and(|query| {
            form_urlencoded::parse(query.as_bytes()).any(|(k, v)| k == "audience" && v == "1")
        })
}

pub(crate) async fn upgrade(
    State(state): State<AppState>,
    ConnectInfo(remote): ConnectInfo<SocketAddr>,
    uri: Uri,
    headers: HeaderMap,
    websocket: WebSocketUpgrade,
) -> Result<Response, AppError> {
    validate_origin(&state.config, &headers)?;
    let ip = client_ip(remote, &headers, state.config.trusted_proxy_hops).to_string();
    if !state.rate_limits.check(
        "voice-connect",
        &ip,
        state.config.websocket_connection_rate_limit,
    ) {
        return Err(AppError::new(
            StatusCode::TOO_MANY_REQUESTS,
            ErrorCode::RateLimited,
            "Too many voice connections.",
        ));
    }
    let denied = || {
        AppError::new(
            StatusCode::FORBIDDEN,
            ErrorCode::AuthorizationDenied,
            "Voice admission denied.",
        )
    };
    let voice = state
        .groups
        .as_ref()
        .and_then(|g| g.voice.as_ref())
        .ok_or_else(denied)?;
    let (token, url) = destination(&uri, voice.address()).ok_or_else(denied)?;
    let handshake = state.sockets.reserve(false)?;
    let admission = state.lifecycle.admit().await.ok_or_else(denied)?;
    let revoked = voice.authorize(&token).ok_or_else(denied)?;
    let revoke_on_drop = revoked.clone().drop_guard();
    drop(admission);
    let audience = voice.audiences().open(wants_audience(&uri));
    let size = state.config.websocket_max_message_bytes.min(262_144);
    Ok(websocket
        .max_message_size(size)
        .max_frame_size(size)
        .on_upgrade(move |socket| async move {
            let _lease = revoke_on_drop;
            let _permit = handshake.authenticated();
            // Tungstenite traces the complete client handshake and payloads.
            // Suppress those records even when the operator enables trace.
            let forward = relay(socket, url, size, &state.config, audience)
                .with_subscriber(tracing::Dispatch::none());
            tokio::select! {
                biased;
                _ = revoked.cancelled() => {},
                _ = state.lifecycle.stopping() => {},
                _ = forward => {},
            }
        }))
}

async fn relay(
    mut client: WebSocket,
    url: Url,
    size: usize,
    config: &AppConfig,
    (mut feed, mut updates): (Feed, tokio::sync::watch::Receiver<Publication>),
) -> Option<()> {
    let limits = WebSocketConfig::default()
        .max_message_size(Some(size))
        .max_frame_size(Some(size));
    let (mut server, _) = timeout(
        config.websocket_auth_timeout,
        connect_async_with_config(url.as_str(), Some(limits), true),
    )
    .await
    .ok()?
    .ok()?;
    let mut limiter = SessionRateLimiter::per_minute(config.signal_rate_limit);
    let wait = config.websocket_heartbeat_timeout;
    let idle = config.websocket_heartbeat_interval + wait;
    let mut ping = interval(config.websocket_heartbeat_interval);
    let mut client_deadline = Instant::now() + idle;
    let mut server_deadline = client_deadline;
    loop {
        tokio::select! {
            _ = sleep_until(client_deadline.min(server_deadline)) => return None,
            _ = ping.tick() => {
                timeout(wait, client.send(Message::Ping(Default::default()))).await.ok()?.ok()?;
                timeout(wait, server.send(Signal::Ping(Default::default()))).await.ok()?.ok()?;
            }
            Ok(()) = updates.changed() => {
                let current = updates.borrow_and_update().clone();
                if let Publication::Publishing(screen) = current {
                    let text = serde_json::to_string(&screen).ok()?;
                    timeout(wait, client.send(Message::Text(text.into()))).await.ok()?.ok()?;
                }
            }
            incoming = client.recv() => {
                client_deadline = Instant::now() + idle;
                if !limiter.check() {
                    return None;
                }
                match incoming?.ok()? {
                    Message::Binary(data) => {
                        feed.observe_viewer(&data);
                        timeout(wait, server.send(Signal::Binary(data))).await.ok()?.ok()?;
                    }
                    Message::Ping(_) | Message::Pong(_) => {},
                    _ => return None,
                }
            }
            incoming = server.next() => {
                server_deadline = Instant::now() + idle;
                match incoming?.ok()? {
                    Signal::Binary(data) => {
                        feed.observe_server(&data);
                        timeout(wait, client.send(Message::Binary(data))).await.ok()?.ok()?;
                    }
                    Signal::Ping(_) | Signal::Pong(_) => {},
                    _ => return None,
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;
    use tokio::net::TcpListener;
    use tokio_tungstenite::{accept_async, client_async};

    #[tokio::test]
    async fn relays_binary_both_ways_and_rejects_text() {
        let private = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let public = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let upstream = Url::parse(&format!("ws://{}/rtc", private.local_addr().unwrap())).unwrap();
        let address = public.local_addr().unwrap();
        let endpoint = format!("ws://{address}/rtc");
        let router = axum::Router::new().route(
            "/rtc",
            axum::routing::get(move |ws: WebSocketUpgrade| async move {
                ws.on_upgrade(move |socket| async move {
                    relay(
                        socket,
                        upstream,
                        1024,
                        &AppConfig::from_env().unwrap(),
                        Audiences::default().open(false),
                    )
                    .await;
                })
            }),
        );
        let task = tokio::spawn(async move { axum::serve(public, router).await.unwrap() });
        timeout(Duration::from_secs(5), async {
            let (mut client, _) = client_async(
                endpoint,
                tokio::net::TcpStream::connect(address).await.unwrap(),
            )
            .await
            .unwrap();
            let mut server = accept_async(private.accept().await.unwrap().0)
                .await
                .unwrap();
            let request = Signal::binary(vec![1, 2]);
            let response = Signal::binary(vec![3, 4]);
            client.send(request.clone()).await.unwrap();
            server.send(response.clone()).await.unwrap();
            for (socket, expected) in [(&mut server, request), (&mut client, response)] {
                let actual = loop {
                    let frame = socket.next().await.unwrap().unwrap();
                    if !frame.is_ping() {
                        break frame;
                    }
                };
                assert_eq!(actual, expected);
            }
            client.send(Signal::text("unexpected")).await.unwrap();
            while let Some(Ok(frame)) = server.next().await {
                assert!(frame.is_ping() || frame.is_close());
            }
        })
        .await
        .unwrap();
        task.abort();
    }

    fn parse(suffix: &str) -> Option<(String, Url)> {
        destination(
            &format!("/api/v1/voice/{suffix}").parse().unwrap(),
            "127.0.0.1:17880".parse().unwrap(),
        )
    }

    #[test]
    fn audience_reports_are_explicit_and_never_forwarded_to_the_sfu() {
        let uri = |suffix: &str| format!("/api/v1/voice/{suffix}").parse::<Uri>().unwrap();
        assert!(!wants_audience(&uri("rtc?access_token=a")));
        assert!(!wants_audience(&uri("rtc/v1?audience=1")));
        assert!(!wants_audience(&uri("rtc?audience=0")));
        assert!(wants_audience(&uri("rtc?access_token=a&audience=1")));
        let (_, url) = parse("rtc?access_token=a&audience=1").unwrap();
        assert_eq!(url.query().unwrap(), "access_token=a");
    }

    #[test]
    fn join_uses_the_authorized_token_and_only_the_private_destination() {
        let (token, url) =
            parse("rtc/v1?access_token=a.b.c&join_request=-_8%3D&url=other&token=other").unwrap();
        assert_eq!(token, "a.b.c");
        assert_eq!(
            url.as_str(),
            "ws://127.0.0.1:17880/rtc/v1?join_request=-_8%3D&access_token=a.b.c"
        );
        let (_, url) =
            parse("rtc?access_token=jwt&protocol=17&auto_subscribe=1&browser=ignored").unwrap();
        assert_eq!(
            url.as_str(),
            "ws://127.0.0.1:17880/rtc?protocol=17&auto_subscribe=1&access_token=jwt"
        );
        assert!(
            destination(
                &"/api/v1/voice/rtc?access_token=jwt".parse().unwrap(),
                "192.0.2.1:17880".parse().unwrap()
            )
            .is_none()
        );
    }

    #[test]
    fn rejects_ambiguous_oversized_and_unrelated_requests() {
        for query in [
            "rtc?access_token=a&access%5ftoken=b",
            "rtc?access_token=a%26access_token=b",
            "rtc?access_token=a&sid=b",
            "rtc?access_token=a&protocol=1&protocol=2",
            "rtc/v1?join_request=YQ==",
            "rtc/v1?access_token=a",
            "rtc/v1?access_token=a&join_request=bad!",
            "rtc/v1?access_token=a&join_request=YQ==&join_request=Yg==",
            "twirp?access_token=a",
        ] {
            assert!(parse(query).is_none(), "{query}");
        }
        assert!(parse(&format!("rtc?access_token=a&x={}", "x".repeat(MAX_QUERY))).is_none());
    }
}
