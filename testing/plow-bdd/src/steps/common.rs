//! Steps and helpers shared by many scenarios.

use cucumber::{gherkin::Step, then};
use serde_json::{json, Value};

use crate::api::{Caller, Response};
use crate::family::{self, ids};
use crate::world::{Case, Mark};
use crate::PlowWorld;

impl PlowWorld {
    /// The intake body for the standard OpenSpec change at a base SHA.
    pub fn intake_body(&self, sha: &str) -> Value {
        json!({
            "source": "openspec",
            "change": "add-thing",
            "repository": format!("memory:{}", ids::REPO),
            "sha": sha,
        })
    }

    /// A team CI token of a run a person with write permission started by hand on the protected
    /// default branch: the caller from whom intake takes a file-based task (PLOW-INTAKE).
    pub fn hand_started_ci(&self) -> Caller {
        let (caller, run) = self.team_ci_run(json!({ "actor_id": ids::MEMBER }));
        self.host.with(|s| {
            if let Some(r) = s.runs.get_mut(&run) {
                r.started_how = "manual".into();
                r.by_hand = Some(true);
            }
        });
        caller
    }

    /// Takes a task through intake from the team's CI, the way a driver does, and keeps its id.
    pub async fn take_task(&mut self) -> Response {
        let sha = self
            .vars
            .get("base")
            .cloned()
            .unwrap_or_else(|| ids::BASE.into());
        let caller = self.hand_started_ci();
        let body = self.intake_body(&sha);
        let r = self.call("POST", "/v1/tasks", Some(body), caller).await;
        assert!(
            r.status == 201 || r.status == 200,
            "the arrangement needs a task, and intake did not give one; {}",
            r.describe()
        );
        let id = r.str_field("/id");
        self.vars.insert("task".into(), id);
        r
    }

    /// Commits a new base on the protected default branch whose profile carries `profile_extra`,
    /// and takes a task there: a task of its own, with its own config SHA.
    pub async fn fresh_task_with(&mut self, profile_extra: &str) -> Response {
        self.new_base(profile_extra);
        self.take_task().await
    }

    /// Commits a new base on the protected default branch, whose profile carries
    /// `profile_extra`; the next intake takes a task of its own there.
    pub fn new_base(&mut self, profile_extra: &str) {
        let sha = self.host.with(|s| s.fresh_id("b"));
        let profile = family::profile_yaml(profile_extra);
        self.host.with(|s| {
            s.commit(
                ids::REPO,
                "main",
                &sha,
                &[(".plow/profiles/default.yaml", &profile)],
            )
        });
        self.vars.insert("base".into(), sha);
    }

    /// Rewrites the company layer at a new commit of the company's config repository.
    pub fn company_layer(&self, merge_bound: &str, extra: &str) {
        let yaml = format!("{}{extra}", family::company_yaml(merge_bound));
        self.host.with(|s| {
            let sha = s.fresh_id("co");
            s.commit(
                ids::COMPANY_REPO,
                "main",
                &sha,
                &[("plow/company.yaml", &yaml)],
            );
        });
    }

    /// intakeTask with this body and caller; the body is kept for `no task is recorded`.
    pub async fn intake(&mut self, body: Value, caller: Caller) -> Response {
        self.intakes.push(body.clone());
        self.call("POST", "/v1/tasks", Some(body), caller).await
    }

    /// Any driver call, so that the journal holds the record of one step call.
    pub async fn some_step_call(&mut self) -> Response {
        let caller = self.team_ci(json!({}));
        let body = self.intake_body(ids::BASE);
        self.call("POST", "/v1/tasks", Some(body), caller).await
    }

    pub fn core_runs_started(&self) -> usize {
        self.recorder.count("startRun")
    }

    /// What the fakes have seen so far, before a call whose effects a row checks.
    pub fn mark(&self) -> Mark {
        Mark {
            runs: self.core_runs_started(),
            registrations: self.recorder.count("registerAttempt"),
        }
    }

    /// Records a row of a refusal table.
    pub fn case(
        &mut self,
        name: &str,
        status: u16,
        code: &str,
        response: Option<Response>,
        before: Mark,
    ) {
        let after = self.mark();
        self.cases.push(Case {
            name: name.into(),
            status,
            code: code.into(),
            response,
            runs_started: after.runs.saturating_sub(before.runs),
            registrations: after.registrations.saturating_sub(before.registrations),
            effects: Vec::new(),
        });
    }

    /// Notes what the last row's call left behind, for a later step to judge.
    pub fn case_effect(&mut self, kind: &str, what: String) {
        if let Some(c) = self.cases.last_mut() {
            c.effects.push((kind.into(), what));
        }
    }

    /// How many attempts the task records, as getTask gives them.
    pub async fn attempts_recorded(&mut self) -> usize {
        let t = self.get_task().await;
        t.field("/attempts")
            .and_then(Value::as_array)
            .map(Vec::len)
            .unwrap_or(0)
    }

    /// Records a row the suite cannot arrange yet, so that the table fails and names why,
    /// while the other rows are still tried.
    pub fn blocked_case(&mut self, name: &str, status: u16, code: &str, why: &str) {
        self.cases.push(Case {
            name: format!("{name} [blocked: {why}]"),
            status,
            code: code.into(),
            response: None,
            runs_started: 0,
            registrations: 0,
            effects: Vec::new(),
        });
    }

    pub async fn attempt_state(&mut self, attempt: &str) -> Value {
        self.get_attempt(attempt).await.body
    }
}

/// The rows of a `| Case | Status | Code |` table.
pub fn rows(step: &Step) -> Vec<(String, u16, String)> {
    let table = step
        .table
        .as_ref()
        .expect("the step carries a table of cases");
    table
        .rows
        .iter()
        .skip(1)
        .map(|r| {
            (
                r[0].trim().to_string(),
                r[1].trim().parse().unwrap_or(0),
                r[2].trim().to_string(),
            )
        })
        .collect()
}

#[then("plow refuses each call with the status and code its row names")]
async fn refuses_each(w: &mut PlowWorld) {
    assert!(!w.cases.is_empty(), "no case of the table was tried");
    let mut wrong = Vec::new();
    for c in &w.cases {
        match &c.response {
            Some(r) if r.status == c.status && r.code() == Some(c.code.as_str()) => {}
            Some(r) => wrong.push(format!(
                "- {}: expected {} {}; {}",
                c.name,
                c.status,
                c.code,
                r.describe()
            )),
            None => wrong.push(format!("- {}: no call was made", c.name)),
        }
    }
    assert!(
        wrong.is_empty(),
        "rows answered otherwise than the table names:\n{}",
        wrong.join("\n")
    );
}

const CAPABILITIES: &[&str] = &[
    "run_proof",
    "merge_at_head",
    "approvals_enforced",
    "label_history",
    "thread_resolver",
    "markup_sanitizer",
    "tracker",
    "delivery_auth",
    "run_reference",
    "run_artifact",
];

/// Checks what a refusal's "naming …" clause asks: a capability in `capability`; otherwise the
/// text the scenario's arrangement put in `expect-named` (a rule, a hardening item's finding),
/// in `details` or `message`; otherwise at least one entry in `details`.
fn check_naming(r: &Response, rest: &str, expect: Option<&str>) {
    let Some(what) = rest.strip_prefix("naming ") else {
        return;
    };
    let token = what.trim_start_matches("the ").trim();
    if CAPABILITIES.contains(&token) {
        assert_eq!(
            r.field("/capability"),
            Some(&json!(token)),
            "the refusal does not name the capability {token}; {}",
            r.describe()
        );
        return;
    }
    let text = format!(
        "{} {}",
        r.body
            .get("details")
            .map(|d| d.to_string())
            .unwrap_or_default(),
        r.body.get("message").and_then(Value::as_str).unwrap_or("")
    );
    if let Some(e) = expect {
        // Several names a refusal must all carry are separated by `|`.
        for part in e.split('|') {
            assert!(
                text.contains(part),
                "the refusal does not name {part:?} ({what}); {}",
                r.describe()
            );
        }
        return;
    }
    let has_details = r
        .body
        .get("details")
        .and_then(Value::as_array)
        .map(|a| !a.is_empty())
        .unwrap_or(false);
    assert!(
        has_details,
        "the refusal names nothing in its details ({what}); {}",
        r.describe()
    );
}

#[then(regex = r"^plow answers (\d{3}) with the code (\w+)(?:, (.*))?$")]
async fn answers_code(w: &mut PlowWorld, status: u16, code: String, rest: String) {
    let r = w.last().clone();
    r.assert_refused(status, &code);
    let expect = w.vars.get("expect-named").cloned();
    check_naming(&r, &rest, expect.as_deref());
}

#[then(regex = r"^the core refuses it with the code (\w+)$")]
async fn core_refuses_code(w: &mut PlowWorld, code: String) {
    let status = match code.as_str() {
        "identity_invalid" => 401,
        "not_permitted" => 403,
        "not_found" => 404,
        "budget_exceeded" | "protected_path" | "no_progress" | "patch_refused" => 422,
        _ => 409,
    };
    w.last().assert_refused(status, &code);
}

#[then(regex = r"^the inputs server answers (\d{3}) with the code (\w+)$")]
async fn inputs_answers(w: &mut PlowWorld, status: u16, code: String) {
    w.last().assert_refused(status, &code);
}

#[then("the inputs server refuses each call with the status and code its row names")]
async fn inputs_refuses_each(w: &mut PlowWorld) {
    refuses_each(w).await;
}

#[then("gives no input")]
async fn gives_no_input(w: &mut PlowWorld) {
    for c in &w.cases {
        if let Some(r) = &c.response {
            assert!(
                r.field("/bundle").is_none() && r.field("/brief").is_none(),
                "{}: inputs were given; {}",
                c.name,
                r.describe()
            );
        }
    }
}

#[then("plow answers 200 with the outcome applied")]
async fn outcome_applied(w: &mut PlowWorld) {
    let r = w.last().clone();
    r.assert_status(200);
    assert_eq!(
        r.field("/outcome"),
        Some(&json!("applied")),
        "{}",
        r.describe()
    );
}

#[then(regex = r"^the core answers (\d{3}) with the code (\w+)(?:, (.*))?$")]
async fn core_answers_code(w: &mut PlowWorld, status: u16, code: String, _rest: String) {
    w.last().assert_refused(status, &code);
}

#[then(regex = r"^plow answers (\d{3}) with the code (\w+) and waitingForPerson true$")]
async fn answers_waiting(w: &mut PlowWorld, status: u16, code: String) {
    let r = w.last().clone();
    r.assert_refused(status, &code);
    assert_eq!(
        r.field("/waitingForPerson"),
        Some(&json!(true)),
        "waitingForPerson is not true; {}",
        r.describe()
    );
}

#[then(regex = r"^the task waits for a person with the kind (\w+)$")]
async fn task_waits_kind(w: &mut PlowWorld, kind: String) {
    let r = w.get_task().await;
    assert_eq!(r.status, 200, "{}", r.describe());
    assert_eq!(
        r.field("/state"),
        Some(&json!("waiting_for_person")),
        "the task does not wait; {}",
        r.describe()
    );
    assert_eq!(
        r.field("/waitingFor/kind"),
        Some(&json!(kind)),
        "the task waits for another kind; {}",
        r.describe()
    );
}

#[then("no attempt is recorded")]
async fn no_attempt_recorded(w: &mut PlowWorld) {
    if !w.cases.is_empty() {
        for c in &w.cases {
            if let Some(r) = &c.response {
                assert!(
                    !(200..300).contains(&r.status),
                    "{}: answered {}; {}",
                    c.name,
                    r.status,
                    r.describe()
                );
            }
            assert_eq!(
                c.registrations, 0,
                "{}: an attempt was registered with the gateway",
                c.name
            );
            assert_eq!(c.runs_started, 0, "{}: a run was started", c.name);
            for (kind, what) in &c.effects {
                assert_ne!(kind, "attempt", "{}: {what}", c.name);
            }
        }
        return;
    }
    let before: usize = w
        .vars
        .get("attempts-before")
        .and_then(|v| v.parse().ok())
        .unwrap_or(0);
    let registered_before: usize = w
        .vars
        .get("register-before")
        .and_then(|v| v.parse().ok())
        .unwrap_or(0);
    assert_eq!(
        w.recorder.count("registerAttempt"),
        registered_before,
        "an attempt was registered with the gateway"
    );
    if w.vars.contains_key("task") {
        let r = w.get_task().await;
        let n = r
            .field("/attempts")
            .and_then(Value::as_array)
            .map(|a| a.len());
        assert_eq!(
            n,
            Some(before),
            "the task's attempts changed; {}",
            r.describe()
        );
    }
}

#[then(regex = r"^no attempt is recorded and no (?:CI )?run is started$")]
async fn no_attempt_no_run(w: &mut PlowWorld) {
    no_attempt_recorded(w).await;
    let runs_before: usize = w
        .vars
        .get("runs-before")
        .and_then(|v| v.parse().ok())
        .unwrap_or(0);
    assert_eq!(
        w.core_runs_started(),
        runs_before,
        "the core started a CI run"
    );
}

#[then("nothing is pushed")]
async fn nothing_pushed(w: &mut PlowWorld) {
    let before: usize = w
        .vars
        .get("push-before")
        .and_then(|v| v.parse().ok())
        .unwrap_or(0);
    assert_eq!(w.recorder.count("push"), before, "the bot-applier pushed");
    assert_eq!(
        w.recorder.count("openOrUpdatePullRequest"),
        w.vars
            .get("pr-before")
            .and_then(|v| v.parse().ok())
            .unwrap_or(0),
        "a pull request was opened or updated"
    );
}

#[then("nothing is merged")]
async fn nothing_merged(w: &mut PlowWorld) {
    assert_eq!(
        w.recorder.count("mergeAtHead"),
        0,
        "plow asked the code host to merge"
    );
    let merged = w.host.with(|s| {
        s.pull_requests.values().any(|p| {
            p.state == plow_ports::code_host::PullRequestState::Merged
                && p.merged_by.as_deref() == Some(ids::BOT)
        })
    });
    assert!(!merged, "the bot merged a pull request");
}

/// An attempt's verification as getAttempt gives it. The field is optional in the contract, and
/// an attempt that leaves it out has had no verification: that reads as `not_run`.
pub fn verification_of(r: &Response) -> String {
    match r.field("/verification") {
        None | Some(Value::Null) => "not_run".into(),
        Some(Value::String(s)) => s.clone(),
        Some(other) => other.to_string(),
    }
}

#[then("the attempt's verification is unchanged")]
async fn verification_unchanged(w: &mut PlowWorld) {
    let side = w.vars.get("side-failures").cloned().unwrap_or_default();
    assert!(side.is_empty(), "{side}");
    let attempt = w.var("attempt");
    let before = w.var("verification-before");
    let r = w.get_attempt(&attempt).await;
    assert_eq!(r.status, 200, "{}", r.describe());
    let now = verification_of(&r);
    assert_eq!(
        now,
        before,
        "the attempt's verification changed; {}",
        r.describe()
    );
}

impl PlowWorld {
    /// Keeps the attempt's verification as it stands, for `the attempt's verification is unchanged`.
    pub async fn remember_verification(&mut self) {
        let attempt = self.var("attempt");
        let r = self.get_attempt(&attempt).await;
        assert_eq!(
            r.status,
            200,
            "the arrangement reads the attempt; {}",
            r.describe()
        );
        self.vars
            .insert("verification-before".into(), verification_of(&r));
    }

    /// Keeps the journal as it stands, as `journal-before`.
    pub async fn remember_journal(&mut self) {
        let rows = self.journal_text().await;
        self.vars.insert(
            "journal-before".into(),
            serde_json::to_string(&rows).unwrap_or_default(),
        );
    }

    /// The journal's rows that were not there at the last `remember_journal`.
    pub async fn journal_rows_since_remembered(&mut self) -> Vec<String> {
        let before: Vec<String> =
            serde_json::from_str(&self.var("journal-before")).unwrap_or_default();
        self.journal_text()
            .await
            .into_iter()
            .filter(|r| !before.contains(r))
            .collect()
    }

    pub fn remember_writes(&mut self) {
        self.vars.insert(
            "push-before".into(),
            self.recorder.count("push").to_string(),
        );
        self.vars.insert(
            "pr-before".into(),
            self.recorder.count("openOrUpdatePullRequest").to_string(),
        );
    }
}
