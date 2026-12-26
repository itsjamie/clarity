#![forbid(unsafe_code)]

pub mod app;
mod client_ip;
pub mod config;
mod gifs;
mod groups;
pub use groups::{probe_voice, snapshot};
pub mod lifecycle;
pub mod limits;
pub mod metrics;
pub mod presence_ws;
pub mod rate_limit;
pub mod ws;

pub use app::{AppState, build_router};
pub use config::AppConfig;
