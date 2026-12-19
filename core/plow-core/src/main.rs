//! plow-core, phase 1: the smallest binary that starts and answers every operation of
//! openapi.yaml with "not implemented", so that the integration suite compiles and runs and
//! fails on its assertions about behaviour.
//!
//! Command line (a test seam the harness relies on, kept by the implementation):
//!
//! - `plow-core migrate --config <file>` applies the journal's migrations under the migration
//!   role and exits;
//! - `plow-core serve --config <file>` serves the steps API, the inputs server and, when the
//!   deployment switches it on, the daemon, on the addresses the config names.

use anyhow::{bail, Context, Result};
use axum::{
    http::{StatusCode, Uri},
    response::IntoResponse,
    routing::{get, post},
    Json, Router,
};
use serde::Deserialize;

#[derive(Debug, Deserialize)]
struct Listen {
    core: String,
    inputs: String,
    daemon: Option<String>,
}

#[derive(Debug, Deserialize)]
struct Deployment {
    listen: Listen,
}

fn read_config(args: &[String]) -> Result<Deployment> {
    let path = args
        .windows(2)
        .find(|w| w[0] == "--config")
        .map(|w| w[1].clone())
        .or_else(|| std::env::var("PLOW_CONFIG").ok())
        .context("no --config <file> and no PLOW_CONFIG")?;
    let text = std::fs::read_to_string(&path).with_context(|| format!("reading {path}"))?;
    toml::from_str(&text).with_context(|| format!("parsing {path}"))
}

async fn not_implemented(uri: Uri) -> impl IntoResponse {
    (
        StatusCode::NOT_IMPLEMENTED,
        Json(serde_json::json!({
            "code": "not_implemented",
            "message": format!("plow-core phase 1 stub: {} is not implemented", uri.path()),
            "waitingForPerson": false
        })),
    )
}

fn core_routes() -> Router {
    let ni = not_implemented;
    Router::new()
        .route("/v1/tasks", post(ni))
        .route("/v1/tasks/{task_id}", get(ni))
        .route("/v1/attempts/{attempt_id}", get(ni))
        .route("/v1/repositories/{repository_id}/sweep", post(ni))
        .route("/v1/tasks/{task_id}/attempts", post(ni))
        .route("/v1/tasks/{task_id}/artifacts", post(ni))
        .route("/v1/attempts/{attempt_id}/validation", post(ni))
        .route("/v1/attempts/{attempt_id}/verification", post(ni))
        .route("/v1/attempts/{attempt_id}/step-runs", post(ni))
        .route("/v1/attempts/{attempt_id}/runs/{run}/claim", post(ni))
        .route("/v1/tasks/{task_id}/reviews", post(ni))
        .route("/v1/attempts/{attempt_id}/apply", post(ni))
        .route("/v1/tasks/{task_id}/merge", post(ni))
        .route("/v1/merges", post(ni))
        .route("/v1/tasks/{task_id}/commands", post(ni))
        .route("/v1/config/explain", get(ni))
        .route("/v1/gate-results", post(ni))
        .fallback(ni)
}

fn inputs_routes() -> Router {
    Router::new()
        .route("/v1/attempts/{attempt_id}/inputs", get(not_implemented))
        .fallback(not_implemented)
}

fn daemon_routes() -> Router {
    Router::new()
        .route("/v1/events/{adapter}", post(not_implemented))
        .fallback(not_implemented)
}

async fn serve(addr: &str, app: Router) -> Result<()> {
    let listener = tokio::net::TcpListener::bind(addr)
        .await
        .with_context(|| format!("binding {addr}"))?;
    axum::serve(listener, app).await?;
    Ok(())
}

#[tokio::main]
async fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().collect();
    match args.get(1).map(String::as_str) {
        Some("migrate") => {
            read_config(&args)?;
            eprintln!("plow-core phase 1 stub: migrate is not implemented; nothing was applied");
            Ok(())
        }
        Some("serve") => {
            let config = read_config(&args)?;
            eprintln!("plow-core phase 1 stub: every operation answers 501 not implemented");
            let core = serve(&config.listen.core, core_routes());
            let inputs = serve(&config.listen.inputs, inputs_routes());
            match config.listen.daemon {
                Some(daemon) => {
                    tokio::try_join!(core, inputs, serve(&daemon, daemon_routes()))?;
                }
                None => {
                    tokio::try_join!(core, inputs)?;
                }
            }
            Ok(())
        }
        _ => bail!("usage: plow-core (migrate|serve) --config <file>"),
    }
}
