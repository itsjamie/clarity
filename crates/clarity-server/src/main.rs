#![forbid(unsafe_code)]

mod probe;

use anyhow::{Context, Result, ensure};
use clarity_server::{AppConfig, AppState, build_router};
use std::{net::SocketAddr, time::Duration};
use tokio::net::TcpListener;
use tracing::info;
use tracing_subscriber::EnvFilter;

#[tokio::main]
async fn main() -> Result<()> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    if args
        .first()
        .is_some_and(|arg| arg.to_string_lossy().starts_with("--groups-"))
    {
        return clarity_server::snapshot::command(&args);
    }
    if std::env::args().nth(1).as_deref() == Some("--probe") {
        let path = std::env::args().nth(2).context("missing probe path")?;
        let bind = AppConfig::bind_address_from_env()?;
        return tokio::time::timeout(Duration::from_secs(2), probe::check(bind, &path))
            .await
            .context("HTTP probe timed out")?;
    }
    let config = AppConfig::from_env().context("invalid Clarity Share configuration")?;
    if args.first().is_some_and(|arg| arg == "--probe-voice") {
        ensure!(args.len() == 1, "unexpected voice probe arguments");
        return clarity_server::probe_voice(config).await;
    }
    init_tracing(&config);
    let address = config.bind_address;
    let state = AppState::try_new(config)?;
    let drain = drain_duration(std::env::var("DRAIN_SECONDS").as_deref().unwrap_or("60"))?;
    let listener = TcpListener::bind(address)
        .await
        .with_context(|| format!("bind clarity-server to {address}"))?;
    let metrics =
        if let Some(address) = std::env::var_os("METRICS_BIND_ADDRESS").filter(|v| !v.is_empty()) {
            let address: SocketAddr = address
                .to_string_lossy()
                .parse()
                .context("invalid METRICS_BIND_ADDRESS")?;
            ensure!(
                address.ip().is_loopback(),
                "metrics must bind to a loopback address"
            );
            let listener = TcpListener::bind(address).await.context("bind metrics")?;
            let router = clarity_server::metrics::router(state.clone());
            Some(tokio::spawn(
                async move { axum::serve(listener, router).await },
            ))
        } else {
            None
        };
    let lifecycle = state.lifecycle.clone();
    let server = axum::serve(
        listener,
        build_router(state.clone()).into_make_service_with_connect_info::<SocketAddr>(),
    )
    .with_graceful_shutdown(async move { lifecycle.stopping().await });
    let mut serving = tokio::spawn(async move { server.await });
    state.lifecycle.ready();
    info!(%address, "clarity-server ready");
    tokio::select! {
        result = &mut serving => return result?.context("serve Clarity Share"),
        () = shutdown_signal() => {}
    }
    info!(seconds = drain.as_secs(), "draining rooms");
    let finish = async {
        state.lifecycle.drain().await;
        let _ = tokio::time::timeout(drain, async {
            while !state.registry.is_empty().await {
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        })
        .await;
        state.registry.shutdown().await;
        while !state.registry.is_empty().await {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        // Let socket writers flush room:closed before ending presence and orphaned links.
        tokio::time::sleep(Duration::from_millis(250)).await;
        state.lifecycle.stop();
        serving.await?.context("stop HTTP server")?;
        while state.sockets.active() != 0 {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        state.shutdown_presence().await;
        Ok::<_, anyhow::Error>(())
    };
    match tokio::time::timeout(drain + Duration::from_secs(5), finish).await {
        Ok(result) => result?,
        Err(_) => {
            state.lifecycle.stop();
            tracing::warn!("shutdown deadline reached");
        }
    }
    if let Some(task) = metrics {
        task.abort();
    }
    info!("clarity-server stopped");
    Ok(())
}

fn drain_duration(raw: &str) -> Result<Duration> {
    let seconds = raw.parse::<u64>().context("invalid DRAIN_SECONDS")?;
    ensure!(
        seconds <= 28800,
        "DRAIN_SECONDS must be between 0 and 28800"
    );
    Ok(Duration::from_secs(seconds))
}

#[test]
fn drain_deadline_allows_immediate_shutdown_and_rejects_invalid_values() {
    assert_eq!(drain_duration("0").unwrap(), Duration::ZERO);
    assert_eq!(drain_duration("28800").unwrap(), Duration::from_secs(28800));
    for raw in ["-1", "28801", "1m"] {
        assert!(drain_duration(raw).is_err());
    }
}

fn init_tracing(config: &AppConfig) {
    let filter = EnvFilter::try_new(&config.log_level).unwrap_or_else(|_| EnvFilter::new("info"));
    if config.environment == clarity_server::config::Environment::Production {
        tracing_subscriber::fmt()
            .with_env_filter(filter)
            .json()
            .init();
    } else {
        tracing_subscriber::fmt()
            .with_env_filter(filter)
            .compact()
            .init();
    }
}

async fn shutdown_signal() {
    let control_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    #[cfg(unix)]
    let terminate = async {
        if let Ok(mut signal) =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        {
            signal.recv().await;
        }
    };
    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();
    tokio::select! { _ = control_c => {}, _ = terminate => {} }
}
