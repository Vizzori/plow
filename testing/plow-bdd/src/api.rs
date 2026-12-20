//! A client of openapi.yaml's contract, with every kind of caller credential the contract names.

use serde_json::Value;
use sha2::Digest;

/// Who makes a call, and with which credential (openapi.yaml's security schemes).
#[derive(Debug, Clone)]
pub enum Caller {
    /// No credential at all.
    Anonymous,
    /// A bearer value that is no valid token.
    Garbage,
    /// A workload identity token of a job (the `workloadIdentityToken` scheme).
    Workload(String),
    /// A machine identity's token (the `machineToken` scheme).
    Machine(String),
    /// A person's sign-in token (the `personToken` scheme).
    Person(String),
    /// An attempt ticket (the `attemptTicket` scheme).
    Ticket(String),
    /// A run the core started, with its proof and, for a step run, its step ticket.
    Run {
        proof: RunCredential,
        step_ticket: Option<String>,
    },
}

#[derive(Debug, Clone)]
pub enum RunCredential {
    /// At `signed`: the run's workload identity token.
    Token(String),
    /// At `read_back`: the key the run published.
    Key(Box<plow_memhost::RunKey>),
}

#[derive(Debug, Clone)]
pub struct Response {
    pub status: u16,
    pub body: Value,
    pub method: String,
    pub path: String,
}

impl Response {
    pub fn code(&self) -> Option<&str> {
        self.body.get("code").and_then(Value::as_str)
    }

    pub fn describe(&self) -> String {
        format!(
            "{} {} answered {} {}",
            self.method, self.path, self.status, self.body
        )
    }

    /// Asserts a refusal with the status and code openapi.yaml gives it.
    pub fn assert_refused(&self, status: u16, code: &str) {
        assert!(
            self.status == status && self.code() == Some(code),
            "expected a refusal {status} {code}; {}",
            self.describe()
        );
    }

    pub fn assert_status(&self, status: u16) {
        assert_eq!(
            self.status,
            status,
            "expected {status}; {}",
            self.describe()
        );
    }

    pub fn field(&self, pointer: &str) -> Option<&Value> {
        self.body.pointer(pointer)
    }

    pub fn str_field(&self, pointer: &str) -> String {
        self.field(pointer)
            .and_then(Value::as_str)
            .unwrap_or_else(|| panic!("no string at {pointer}; {}", self.describe()))
            .to_string()
    }
}

static NONCE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

pub async fn call(
    http: &reqwest::Client,
    base: &str,
    method: &str,
    path: &str,
    body: Option<&Value>,
    caller: &Caller,
) -> Response {
    let url = format!("{base}{path}");
    let bytes = body
        .map(|b| serde_json::to_vec(b).unwrap_or_default())
        .unwrap_or_default();
    let m = reqwest::Method::from_bytes(method.as_bytes()).unwrap_or(reqwest::Method::GET);
    let mut req = http.request(m, &url);
    if body.is_some() {
        req = req
            .header("content-type", "application/json")
            .body(bytes.clone());
    }
    req = match caller {
        Caller::Anonymous => req,
        Caller::Garbage => req.bearer_auth("not-a-token"),
        Caller::Workload(t) | Caller::Machine(t) | Caller::Person(t) | Caller::Ticket(t) => {
            req.bearer_auth(t)
        }
        Caller::Run { proof, step_ticket } => {
            let mut r = match proof {
                RunCredential::Token(t) => req.bearer_auth(t),
                RunCredential::Key(k) => {
                    let time = std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .map(|d| d.as_secs() as i64)
                        .unwrap_or(0);
                    let nonce = format!(
                        "n{}",
                        NONCE.fetch_add(1, std::sync::atomic::Ordering::SeqCst)
                    );
                    let path_only = path.split('?').next().unwrap_or(path);
                    let header = k.sign_call(
                        method,
                        path_only,
                        &bytes,
                        step_ticket.as_deref(),
                        time,
                        &nonce,
                    );
                    req.header(plow_protocol::headers::RUN_SIGNATURE, header)
                }
            };
            if let Some(t) = step_ticket {
                r = r.header(plow_protocol::headers::STEP_TICKET, t);
            }
            r
        }
    };
    let _ = sha2::Sha256::digest(&bytes);
    match req.send().await {
        Ok(resp) => {
            let status = resp.status().as_u16();
            let text = resp.text().await.unwrap_or_default();
            let body = serde_json::from_str(&text).unwrap_or(Value::String(text));
            Response {
                status,
                body,
                method: method.into(),
                path: path.into(),
            }
        }
        Err(e) => Response {
            status: 0,
            body: Value::String(format!("no answer: {e}")),
            method: method.into(),
            path: path.into(),
        },
    }
}
