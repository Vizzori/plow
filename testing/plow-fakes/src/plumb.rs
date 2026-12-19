//! A fake of plumb's review service: `submitReview` and `getReview`.

use axum::{
    extract::{Path, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use plow_memhost::Recorder;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

/// What plumb answers for one revision (head SHA).
#[derive(Debug, Clone)]
pub enum PlumbAnswer {
    /// plumb never answers for it: the review stays queued.
    Silent,
    /// A completed review with these findings and this depth decision.
    Completed {
        findings: Vec<Value>,
        audit: String,
        confidence: f64,
    },
    NotCompleted {
        reason: String,
    },
}

#[derive(Debug, Default)]
pub struct PlumbState {
    pub answers: BTreeMap<String, PlumbAnswer>,
    /// Submitted reviews: review id → the request body.
    pub submitted: BTreeMap<String, Value>,
    pub down: bool,
}

#[derive(Clone)]
pub struct FakePlumb {
    pub state: Arc<Mutex<PlumbState>>,
    pub recorder: Recorder,
}

impl FakePlumb {
    pub fn new(recorder: Recorder) -> Self {
        Self {
            state: Arc::new(Mutex::new(PlumbState::default())),
            recorder,
        }
    }

    pub fn with<R>(&self, f: impl FnOnce(&mut PlumbState) -> R) -> R {
        let mut g = self.state.lock().unwrap_or_else(|e| e.into_inner());
        f(&mut g)
    }

    pub fn router(&self) -> Router {
        Router::new()
            .route("/v1/projects/{project}/reviews", post(submit))
            .route("/v1/reviews/{id}", get(get_review))
            .with_state(self.clone())
    }
}

async fn submit(
    State(f): State<FakePlumb>,
    Path(project): Path<String>,
    Json(body): Json<Value>,
) -> Response {
    f.recorder.record(
        "plumb",
        "review",
        "submitReview",
        json!({ "project": project, "request": body }),
    );
    f.with(|s| {
        if s.down {
            return StatusCode::SERVICE_UNAVAILABLE.into_response();
        }
        let revision = body
            .pointer("/change/revision")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let id = format!("rv-{revision}");
        let again = s.submitted.contains_key(&id);
        s.submitted.insert(id.clone(), body);
        let status = if again {
            StatusCode::OK
        } else {
            StatusCode::ACCEPTED
        };
        (status, Json(json!({ "id": id, "status": "queued" }))).into_response()
    })
}

async fn get_review(State(f): State<FakePlumb>, Path(id): Path<String>) -> Response {
    f.recorder
        .record("plumb", "review", "getReview", json!({ "reviewId": id }));
    f.with(|s| {
        if s.down {
            return StatusCode::SERVICE_UNAVAILABLE.into_response();
        }
        let Some(req) = s.submitted.get(&id) else {
            return (StatusCode::NOT_FOUND, Json(json!({"code": "not_found"}))).into_response();
        };
        let change = req.pointer("/change/id").and_then(|v| v.as_str()).unwrap_or("").to_string();
        let revision = req.pointer("/change/revision").and_then(|v| v.as_str()).unwrap_or("").to_string();
        let base = json!({ "reviewId": id, "changeId": change, "revision": revision, "findings": [] });
        let mut out = base;
        match s.answers.get(&revision).cloned().unwrap_or(PlumbAnswer::Silent) {
            PlumbAnswer::Silent => out["status"] = json!("queued"),
            PlumbAnswer::Completed { findings, audit, confidence } => {
                out["status"] = json!("completed");
                out["findings"] = json!(findings);
                out["depth"] = json!({ "level": "normal", "audit": audit, "confidence": confidence, "reasons": [] });
            }
            PlumbAnswer::NotCompleted { reason } => {
                out["status"] = json!("not_completed");
                out["reason"] = json!(reason);
            }
        }
        (StatusCode::OK, Json(out)).into_response()
    })
}
