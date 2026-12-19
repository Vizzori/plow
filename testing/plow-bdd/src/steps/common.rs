//! Steps and helpers shared by many scenarios.

use cucumber::{gherkin::Step, then};
use serde_json::{json, Value};

use crate::api::{Caller, Response};
use crate::family::{self, ids};
use crate::world::Case;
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
        let caller = self.team_ci(json!({ "actor_id": ids::MEMBER }));
        self.host.with(|s| {
            if let Some(r) = s
                .runs
                .values_mut()
                .max_by_key(|r| r.id.trim_start_matches("run").parse::<u64>().unwrap_or(0))
            {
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

    /// Any driver call, so that the journal holds the record of one step call.
    pub async fn some_step_call(&mut self) -> Response {
        let caller = self.team_ci(json!({}));
        let body = self.intake_body(ids::BASE);
        self.call("POST", "/v1/tasks", Some(body), caller).await
    }

    pub fn core_runs_started(&self) -> usize {
        self.recorder.count("startRun")
    }

    /// Records a row of a refusal table.
    pub fn case(
        &mut self,
        name: &str,
        status: u16,
        code: &str,
        response: Option<Response>,
        runs_before: usize,
    ) {
        let runs_started = self.core_runs_started().saturating_sub(runs_before);
        self.cases.push(Case {
            name: name.into(),
            status,
            code: code.into(),
            response,
            runs_started,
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

fn check_naming(r: &Response, rest: &str) {
    let Some(what) = rest.strip_prefix("naming ") else {
        return;
    };
    let body = r.body.to_string();
    let token = what.trim_start_matches("the ").trim();
    if token.chars().all(|c| c.is_ascii_lowercase() || c == '_') && !token.contains(' ') {
        assert!(
            body.contains(token),
            "the refusal does not name {token}; {}",
            r.describe()
        );
    } else {
        let named = r
            .body
            .get("details")
            .map(|d| d.as_array().map(|a| !a.is_empty()).unwrap_or(false))
            .unwrap_or(false)
            || r.body
                .get("message")
                .and_then(Value::as_str)
                .map(|m| !m.is_empty())
                .unwrap_or(false);
        assert!(
            named,
            "the refusal names nothing ({what}); {}",
            r.describe()
        );
    }
}

#[then(regex = r"^plow answers (\d{3}) with the code (\w+)(?:, (.*))?$")]
async fn answers_code(w: &mut PlowWorld, status: u16, code: String, rest: String) {
    let r = w.last().clone();
    r.assert_refused(status, &code);
    check_naming(&r, &rest);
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

#[then("the attempt's verification is unchanged")]
async fn verification_unchanged(w: &mut PlowWorld) {
    let attempt = w.var("attempt");
    let before = w.var("verification-before");
    let r = w.get_attempt(&attempt).await;
    assert_eq!(r.status, 200, "{}", r.describe());
    let now = r
        .field("/verification")
        .map(|v| v.to_string())
        .unwrap_or_else(|| "null".into());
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
        let v = r
            .field("/verification")
            .map(|v| v.to_string())
            .unwrap_or_else(|| "null".into());
        self.vars.insert("verification-before".into(), v);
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
