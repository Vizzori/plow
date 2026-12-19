//! The HTTP surface through which plow's core reaches the in-memory host: one route per port
//! operation, `POST /ports/<port>/<operation>` with the operation's arguments as a JSON object,
//! answering `{"ok": <result>}` or `{"err": <PortError>}`. The core's `memory` platform adapter
//! is a client of this surface; the conformance suite runs against it as against any adapter.
//!
//! It also serves the CI's key set at `/issuers/ci/jwks.json`, and the manifests, profile and
//! published lists at `/published/<item>`.

use axum::{
    extract::{Path, State},
    routing::{get, post},
    Json, Router,
};
use plow_ports::ci::*;
use plow_ports::code_host::*;
use plow_ports::tracker::TrackerPort;
use plow_ports::*;
use serde::de::DeserializeOwned;
use serde_json::{json, Value};

use crate::MemHost;

fn arg<T: DeserializeOwned>(v: &Value, k: &str) -> Result<T, PortError> {
    serde_json::from_value(v.get(k).cloned().unwrap_or(Value::Null))
        .map_err(|e| PortError::Refused(format!("argument {k}: {e}")))
}

fn wrap<T: serde::Serialize>(r: PortResult<T>) -> Value {
    match r {
        Ok(v) => json!({ "ok": v }),
        Err(e) => json!({ "err": e }),
    }
}

async fn dispatch(h: &MemHost, port: &str, op: &str, a: &Value) -> Value {
    macro_rules! call {
        ($e:expr) => {
            wrap((async { $e }).await)
        };
    }
    match (port, op) {
        ("code_host", "resolveRepository") => {
            call!(h.resolve_repository(&arg(a, "repository")?).await)
        }
        ("code_host", "protectedHead") => call!(h.protected_head(&arg(a, "query")?).await),
        ("code_host", "readFiles") => call!(
            h.read_files(
                &arg(a, "repository")?,
                &arg(a, "commit")?,
                &arg::<Vec<String>>(a, "paths")?
            )
            .await
        ),
        ("code_host", "readBranchHead") => call!(
            h.read_branch_head(&arg(a, "repository")?, &arg::<String>(a, "branch")?)
                .await
        ),
        ("code_host", "push") => call!(h.push(&arg(a, "request")?).await),
        ("code_host", "openOrUpdatePullRequest") => {
            call!(h.open_or_update_pull_request(&arg(a, "draft")?).await)
        }
        ("code_host", "markReady") => call!(h.mark_ready(&arg(a, "pullRequest")?).await),
        ("code_host", "readPullRequest") => {
            call!(h.read_pull_request(&arg(a, "pullRequest")?).await)
        }
        ("code_host", "mergeAtHead") => call!(
            h.merge_at_head(&arg(a, "pullRequest")?, &arg(a, "expectedHead")?)
                .await
        ),
        ("code_host", "readMergeRecord") => {
            call!(h.read_merge_record(&arg(a, "pullRequest")?).await)
        }
        ("code_host", "readApprovalPolicy") => {
            call!(h.read_approval_policy(&arg(a, "repository")?).await)
        }
        ("code_host", "postComment") => call!(
            h.post_comment(&arg(a, "target")?, &arg::<String>(a, "text")?)
                .await
        ),
        ("code_host", "postThread") => call!(
            h.post_thread(
                &arg(a, "pullRequest")?,
                &arg::<String>(a, "path")?,
                &arg::<String>(a, "text")?
            )
            .await
        ),
        ("code_host", "readComment") => call!(h.read_comment(&arg(a, "comment")?).await),
        ("code_host", "listCommentsSince") => call!(
            h.list_comments_since(
                &arg(a, "repository")?,
                arg::<Option<String>>(a, "since")?.as_deref()
            )
            .await
        ),
        ("code_host", "readThread") => call!(h.read_thread(&arg(a, "thread")?).await),
        ("code_host", "setMarker") => call!(
            h.set_marker(&arg(a, "target")?, &arg::<String>(a, "marker")?)
                .await
        ),
        ("code_host", "clearMarker") => call!(
            h.clear_marker(&arg(a, "target")?, &arg::<String>(a, "marker")?)
                .await
        ),
        ("code_host", "readMarkerEvents") => call!(h.read_marker_events(&arg(a, "target")?).await),
        ("code_host", "setStatus") => call!(
            h.set_status(
                &arg(a, "repository")?,
                &arg(a, "commit")?,
                &arg::<String>(a, "state")?
            )
            .await
        ),
        ("code_host", "readHeadChecks") => call!(h.read_head_checks(&arg(a, "pullRequest")?).await),
        ("code_host", "readActor") => call!(h.read_actor(&arg(a, "actor")?).await),
        ("code_host", "whoAmI") => call!(h.who_am_i().await),
        ("code_host", "readPermission") => call!(
            h.read_permission(
                &arg(a, "repository")?,
                &arg(a, "actor")?,
                arg::<Option<String>>(a, "branch")?.as_deref(),
                arg(a, "purpose")?
            )
            .await
        ),
        ("code_host", "openRevertPullRequest") => {
            call!(h.open_revert_pull_request(&arg(a, "pullRequest")?).await)
        }
        ("code_host", "botPosture") => call!(h.bot_posture(&arg(a, "repository")?).await),
        ("ci", "startRun") => call!(h.start_run(&arg(a, "request")?).await),
        ("ci", "resolveQueueItem") => {
            call!(h.resolve_queue_item(&arg::<String>(a, "queueItem")?).await)
        }
        ("ci", "proveRun") => call!(h.prove_run(&arg(a, "expected")?, &arg(a, "proof")?).await),
        ("ci", "rerun") => call!(
            h.rerun(&arg(a, "project")?, &arg::<String>(a, "taskId")?)
                .await
        ),
        ("ci", "readRun") => call!(h.read_run(&arg(a, "run")?).await),
        ("ci", "fetchArtifact") => call!(
            h.fetch_artifact(&arg(a, "run")?, &arg::<String>(a, "name")?)
                .await
        ),
        ("ci", "fetchFailedLogs") => call!(h.fetch_failed_logs(&arg(a, "run")?).await),
        ("ci", "protectedPaths") => call!(h.protected_paths(&arg(a, "repository")?).await),
        ("ci", "verifyHardening") => call!(
            h.verify_hardening(&arg(a, "project")?, arg(a, "kind")?, &arg(a, "commit")?)
                .await
        ),
        ("tracker", "readIssueSnapshot") => call!(h.read_issue_snapshot(&arg(a, "issue")?).await),
        ("tracker", "readStartSignal") => call!(h.read_start_signal(&arg(a, "issue")?).await),
        ("tracker", "openIssue") => call!(
            h.open_issue(
                &arg(a, "repository")?,
                &arg::<String>(a, "title")?,
                &arg::<String>(a, "body")?
            )
            .await
        ),
        _ => json!({ "err": PortError::Unsupported(format!("{port}.{op}")) }),
    }
}

async fn port_call(
    State(h): State<MemHost>,
    Path((port, op)): Path<(String, String)>,
    Json(args): Json<Value>,
) -> Json<Value> {
    if port == "tracker" && !h.with(|s| s.tracker_configured) {
        return Json(json!({ "err": PortError::Unsupported("no tracker is configured".into()) }));
    }
    Json(dispatch(&h, &port, &op, &args).await)
}

async fn published(State(h): State<MemHost>, Path(item): Path<String>) -> Json<Value> {
    Json(match item.as_str() {
        "code-host-manifest" => json!(CodeHostPort::manifest(&h)),
        "ci-manifest" => json!(CiPort::manifest(&h)),
        "workload-identity-profile" => json!(h.workload_identity_profile()),
        "markup-list" => json!(CodeHostPort::markup_list(&h)),
        "tracker-markup-list" => json!(TrackerPort::markup_list(&h)),
        "write-surface" => json!(h.write_surface()),
        "permission-mapping" => json!(h.permission_mapping()),
        "hardening-checklist" => json!(h.hardening_checklist()),
        "tracker" => json!(h.with(|s| s.tracker_configured)),
        _ => Value::Null,
    })
}

async fn jwks(State(h): State<MemHost>) -> Json<Value> {
    Json(h.ci_issuer.jwks())
}

pub fn router(host: MemHost) -> Router {
    Router::new()
        .route("/ports/{port}/{op}", post(port_call))
        .route("/published/{item}", get(published))
        .route("/issuers/ci/jwks.json", get(jwks))
        .with_state(host)
}

/// Serves the in-memory host on an ephemeral local port and gives its base URL.
pub async fn spawn(host: MemHost) -> anyhow::Result<String> {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let addr = listener.local_addr()?;
    tokio::spawn(async move {
        let _ = axum::serve(listener, router(host)).await;
    });
    Ok(format!("http://{addr}"))
}

// Silence the unused import lint for StartRequest etc. used only through `arg`.
#[allow(dead_code)]
fn _types(_: StartRequest, _: PushRequest) {}
