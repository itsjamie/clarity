//! HTTP smoke checks for the shell-free runtime image.
use std::net::SocketAddr;

use anyhow::{Result, ensure};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

pub async fn check(mut address: SocketAddr, path: &str) -> Result<()> {
    ensure!(
        matches!(path, "/" | "/readyz" | "/healthz"),
        "invalid probe path"
    );
    if address.ip().is_unspecified() {
        address.set_ip(if address.is_ipv4() {
            std::net::Ipv4Addr::LOCALHOST.into()
        } else {
            std::net::Ipv6Addr::LOCALHOST.into()
        });
    }
    let mut socket = tokio::net::TcpStream::connect(address).await?;
    socket
        .write_all(
            format!("GET {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")
                .as_bytes(),
        )
        .await?;
    let mut status = [0; 13];
    socket.read_exact(&mut status).await?;
    ensure!(&status == b"HTTP/1.1 200 ", "HTTP probe failed");
    Ok(())
}

#[tokio::test]
async fn checks_response_status_and_limits_paths() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let router = axum::Router::new()
        .route("/healthz", axum::routing::get(|| async { "ok" }))
        .route(
            "/readyz",
            axum::routing::get(|| async { axum::http::StatusCode::SERVICE_UNAVAILABLE }),
        );
    let task = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    check(address, "/healthz").await.unwrap();
    assert!(check(address, "/readyz").await.is_err());
    assert!(check(address, "/metrics").await.is_err());
    task.abort();
}
