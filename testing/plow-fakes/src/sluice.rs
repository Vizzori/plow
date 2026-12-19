//! A fake of sluice's admin API and attempt edge.

use axum::{
    extract::{Path, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::{delete, get, post, put},
    Json, Router,
};
use plow_memhost::Recorder;
use serde_json::{json, Value};
use sha2::Digest;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

#[derive(Debug, Clone, Default)]
pub struct FakeTeam {
    pub body: Value,
    /// The team's monthly budget left, in the budget unit; registration fails beyond it.
    pub monthly_left: f64,
}

#[derive(Debug, Clone)]
pub struct FakeAttempt {
    pub team: String,
    pub budget: f64,
    pub reserved_for: String,
    pub reference: Option<String>,
    /// registered, ticketed, active, expired, revoked
    pub state: String,
    pub ticket_hash: Option<String>,
    pub key_expires_at: Option<String>,
    pub edge: Option<String>,
    pub spent: f64,
    /// Whether the spend is final; a test sets it false for "spend not known yet".
    pub final_spend: bool,
    pub key: Option<String>,
}

#[derive(Debug, Default)]
pub struct SluiceState {
    pub teams: BTreeMap<String, FakeTeam>,
    pub attempts: BTreeMap<String, FakeAttempt>,
    /// The admin side does not answer.
    pub down: bool,
    /// Every registration is refused for the team's monthly budget.
    pub refuse_registrations: bool,
    /// Ticket requests are refused.
    pub refuse_tickets: bool,
    /// sluice has not reported any attempt's spend as final yet.
    pub spend_unknown: bool,
    /// What the trusted edge answers to the model patch check: the text of the model's reply,
    /// or `None` for an edge that does not answer.
    pub model_reply: Option<String>,
    pub next: u64,
}

#[derive(Clone)]
pub struct FakeSluice {
    pub state: Arc<Mutex<SluiceState>>,
    pub recorder: Recorder,
}

fn money(v: &Value) -> f64 {
    v.get("amount")
        .and_then(|a| a.as_str())
        .and_then(|a| a.parse().ok())
        .unwrap_or(f64::NAN)
}

fn m(amount: f64) -> Value {
    json!({ "amount": format!("{amount}"), "currency": "EUR" })
}

fn err(status: StatusCode, code: &str) -> Response {
    (status, Json(json!({ "code": code, "message": code }))).into_response()
}

fn spend_view(id: &str, a: &FakeAttempt) -> Value {
    json!({
        "attemptId": id,
        "teamId": a.team,
        "state": a.state,
        "budget": m(a.budget),
        "spent": m(a.spent),
        "reserved": m(0.0),
        "final": a.final_spend,
    })
}

impl FakeSluice {
    pub fn new(recorder: Recorder) -> Self {
        let state = SluiceState {
            model_reply: Some(r#"{"verdict":"clean","reasons":[]}"#.into()),
            ..SluiceState::default()
        };
        Self {
            state: Arc::new(Mutex::new(state)),
            recorder,
        }
    }

    pub fn with<R>(&self, f: impl FnOnce(&mut SluiceState) -> R) -> R {
        let mut g = self.state.lock().unwrap_or_else(|e| e.into_inner());
        f(&mut g)
    }

    fn record(&self, op: &str, args: Value) {
        self.recorder.record("sluice", "admin", op, args);
    }

    /// The attempt edge: exchanges a ticket for the attempt key. Only a ticket shown at the
    /// edge it names buys a key; `from_edge` is false for a ticket shown anywhere else.
    pub fn exchange(&self, ticket: &str, from_edge: bool) -> Option<String> {
        self.recorder.record(
            "sluice",
            "edge",
            "exchangeTicket",
            json!({ "fromEdge": from_edge }),
        );
        if !from_edge {
            return None;
        }
        let hash = hex(&sha2::Sha256::digest(ticket.as_bytes()));
        self.with(|s| {
            let (id, a) = s
                .attempts
                .iter_mut()
                .find(|(_, a)| a.ticket_hash.as_deref() == Some(hash.as_str()))?;
            if a.state == "revoked" || a.state == "expired" {
                return None;
            }
            a.state = "active".into();
            let key = a.key.get_or_insert_with(|| format!("key-{id}")).clone();
            Some(key)
        })
    }

    /// Whether a model request with the attempt's key would be served now.
    pub fn key_works(&self, attempt_id: &str) -> bool {
        self.with(|s| {
            s.attempts
                .get(attempt_id)
                .map(|a| a.state == "active")
                .unwrap_or(false)
        })
    }

    pub fn router(&self) -> Router {
        Router::new()
            .route("/v1/admin/teams/{team}", put(put_team))
            .route("/v1/admin/attempts/{id}", put(register))
            .route("/v1/admin/attempts/{id}/ticket", post(ticket))
            .route("/v1/admin/attempts/{id}/spend", get(spend))
            .route("/v1/admin/attempts/{id}/key", delete(revoke))
            .route("/v1/messages", post(trusted_message))
            .with_state(self.clone())
    }
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

async fn put_team(
    State(f): State<FakeSluice>,
    Path(team): Path<String>,
    Json(body): Json<Value>,
) -> Response {
    f.record("putTeam", json!({ "teamId": team, "team": body }));
    if f.with(|s| s.down) {
        return err(StatusCode::SERVICE_UNAVAILABLE, "store_unavailable");
    }
    let left = money(body.get("budget").unwrap_or(&Value::Null));
    f.with(|s| {
        let t = s.teams.entry(team).or_default();
        t.body = body.clone();
        if t.monthly_left == 0.0 {
            t.monthly_left = left;
        }
    });
    (StatusCode::OK, Json(body)).into_response()
}

async fn register(
    State(f): State<FakeSluice>,
    Path(id): Path<String>,
    Json(body): Json<Value>,
) -> Response {
    f.record(
        "registerAttempt",
        json!({ "attemptId": id, "registration": body }),
    );
    let budget = money(body.get("budget").unwrap_or(&Value::Null));
    let team = body
        .get("teamId")
        .and_then(|t| t.as_str())
        .unwrap_or("")
        .to_string();
    f.with(|s| {
        if s.down {
            return err(StatusCode::SERVICE_UNAVAILABLE, "store_unavailable");
        }
        if let Some(a) = s.attempts.get(&id) {
            if a.team == team && a.budget == budget {
                return (StatusCode::OK, Json(spend_view(&id, a))).into_response();
            }
            return err(StatusCode::CONFLICT, "attempt_exists");
        }
        if s.refuse_registrations {
            return err(StatusCode::UNPROCESSABLE_ENTITY, "budget_exceeded");
        }
        if let Some(t) = s.teams.get_mut(&team) {
            if t.monthly_left < budget {
                return err(StatusCode::UNPROCESSABLE_ENTITY, "budget_exceeded");
            }
            t.monthly_left -= budget;
        }
        let a = FakeAttempt {
            team,
            budget,
            reserved_for: body
                .get("reservedFor")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .into(),
            reference: body
                .get("reference")
                .and_then(|v| v.as_str())
                .map(str::to_string),
            state: "registered".into(),
            ticket_hash: None,
            key_expires_at: None,
            edge: None,
            spent: 0.0,
            final_spend: false,
            key: None,
        };
        let view = spend_view(&id, &a);
        s.attempts.insert(id.clone(), a);
        (StatusCode::CREATED, Json(view)).into_response()
    })
}

async fn ticket(
    State(f): State<FakeSluice>,
    Path(id): Path<String>,
    Json(body): Json<Value>,
) -> Response {
    f.record("createTicket", json!({ "attemptId": id, "request": body }));
    f.with(|s| {
        if s.down {
            return err(StatusCode::SERVICE_UNAVAILABLE, "store_unavailable");
        }
        if s.refuse_tickets {
            return err(StatusCode::CONFLICT, "attempt_closed");
        }
        s.next += 1;
        let n = s.next;
        let Some(a) = s.attempts.get_mut(&id) else {
            return err(StatusCode::NOT_FOUND, "attempt_unknown");
        };
        if a.state == "revoked" || a.state == "expired" || a.key.is_some() {
            return err(StatusCode::CONFLICT, "attempt_closed");
        }
        let ticket = format!("tkt-{id}-{n}");
        a.ticket_hash = Some(hex(&sha2::Sha256::digest(ticket.as_bytes())));
        a.state = "ticketed".into();
        a.key_expires_at = body
            .get("keyExpiresAt")
            .and_then(|v| v.as_str())
            .map(str::to_string);
        a.edge = body
            .get("edge")
            .and_then(|v| v.as_str())
            .map(str::to_string);
        (
            StatusCode::CREATED,
            Json(json!({ "ticket": ticket, "expiresAt": "2099-01-01T00:00:00Z" })),
        )
            .into_response()
    })
}

async fn spend(State(f): State<FakeSluice>, Path(id): Path<String>) -> Response {
    f.record("getAttemptSpend", json!({ "attemptId": id }));
    f.with(|s| {
        if s.down {
            return err(StatusCode::SERVICE_UNAVAILABLE, "store_unavailable");
        }
        match s.attempts.get(&id) {
            Some(a) => {
                let mut v = spend_view(&id, a);
                if s.spend_unknown {
                    v["final"] = json!(false);
                }
                (StatusCode::OK, Json(v)).into_response()
            }
            None => err(StatusCode::NOT_FOUND, "attempt_unknown"),
        }
    })
}

async fn revoke(State(f): State<FakeSluice>, Path(id): Path<String>) -> Response {
    f.record("revokeAttemptKey", json!({ "attemptId": id }));
    f.with(|s| {
        if s.down {
            return err(StatusCode::SERVICE_UNAVAILABLE, "store_unavailable");
        }
        match s.attempts.get_mut(&id) {
            Some(a) => {
                a.state = "revoked".into();
                a.ticket_hash = None;
                // Once the key can no longer spend and nothing is in flight, the spend is final.
                a.final_spend = true;
                StatusCode::NO_CONTENT.into_response()
            }
            None => err(StatusCode::NOT_FOUND, "attempt_unknown"),
        }
    })
}

/// The trusted edge's Messages endpoint, which the validator's model patch check calls. The
/// prompt and the reply's form are plow's own design (no feature fixes them yet); the fake
/// answers the configured text in the Messages format.
async fn trusted_message(State(f): State<FakeSluice>, Json(body): Json<Value>) -> Response {
    f.recorder.record(
        "sluice",
        "trusted_edge",
        "createMessage",
        json!({ "model": body.get("model") }),
    );
    match f.with(|s| s.model_reply.clone()) {
        None => err(StatusCode::SERVICE_UNAVAILABLE, "upstream_unavailable"),
        Some(text) => (
            StatusCode::OK,
            Json(json!({
                "id": "msg-1", "type": "message", "role": "assistant",
                "content": [{ "type": "text", "text": text }],
                "stop_reason": "end_turn",
                "usage": { "input_tokens": 10, "output_tokens": 5 }
            })),
        )
            .into_response(),
    }
}
