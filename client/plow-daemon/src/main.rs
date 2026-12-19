//! plow-daemon, phase 1: answers `receiveHostEvent` with "not implemented".
//!
//! `plow-daemon serve --config <file>` reads `[listen] daemon` from the same deployment config
//! the core reads (a test seam the harness relies on).

use anyhow::{bail, Context, Result};
use axum::{http::StatusCode, response::IntoResponse, routing::post, Json, Router};
use serde::Deserialize;

#[derive(Deserialize)]
struct Listen {
    daemon: String,
}

#[derive(Deserialize)]
struct Deployment {
    listen: Listen,
}

async fn not_implemented() -> impl IntoResponse {
    (
        StatusCode::NOT_IMPLEMENTED,
        Json(serde_json::json!({
            "code": "not_implemented",
            "message": "plow-daemon phase 1 stub: receiveHostEvent is not implemented",
            "waitingForPerson": false
        })),
    )
}

#[tokio::main]
async fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).map(String::as_str) != Some("serve") {
        bail!("usage: plow-daemon serve --config <file>");
    }
    let path = args
        .windows(2)
        .find(|w| w[0] == "--config")
        .map(|w| w[1].clone())
        .context("no --config <file>")?;
    let config: Deployment = toml::from_str(&std::fs::read_to_string(&path)?)?;
    let app = Router::new()
        .route("/v1/events/{adapter}", post(not_implemented))
        .fallback(not_implemented);
    let listener = tokio::net::TcpListener::bind(&config.listen.daemon).await?;
    axum::serve(listener, app).await?;
    Ok(())
}
