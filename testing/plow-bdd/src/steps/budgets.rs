//! PLOW-BUDGETS: the task budget and the team's daily ceiling are checked before an attempt.

use cucumber::{given, then, when};
use serde_json::{json, Value};

use crate::api::{self, Caller};
use crate::drive::{artifact, report};
use crate::family;
use crate::PlowWorld;

impl PlowWorld {
    /// A task of its own at a new base whose profile sets these budgets.
    pub async fn budget_task(&mut self, task: u32, per_attempt: u32, model_check: u32) {
        self.new_base_profile(&family::profile_with(task, per_attempt, model_check, ""));
        self.take_task().await;
    }

    /// An attempt of the task that ended and whose spend sluice reports as `spent`, final; the
    /// driver's read records the end, and the core charges it.
    pub async fn charged_attempt(&mut self, spent: f64) -> String {
        let attempt = self.start_attempt("code", &["1.1"]).await;
        let (r, _) = self.receive_inputs(&attempt).await;
        assert_eq!(r.status, 200, "{}", r.describe());
        self.sluice.with(|s| {
            if let Some(a) = s.attempts.get_mut(&attempt) {
                a.spent = spent;
            }
        });
        let run = self.core_run(&attempt, "attempt").await;
        let tag = rand::random::<u32>();
        self.finish_attempt_run(
            &run.id,
            &artifact(
                Some(self.patch(&[("src/thing.rs", &format!("pub fn f{tag}() {{}}"))])),
                report("patch"),
            ),
        );
        let a = self.get_attempt(&attempt).await;
        assert_eq!(
            a.field("/state"),
            Some(&json!("finished")),
            "the arrangement needs the attempt's end recorded; {}",
            a.describe()
        );
        attempt
    }

    /// An attempt of the task that is running: its VM has its inputs.
    pub async fn running_attempt_of_task(&mut self) -> String {
        let attempt = self.start_attempt("code", &["1.1"]).await;
        let (r, _) = self.receive_inputs(&attempt).await;
        assert_eq!(r.status, 200, "{}", r.describe());
        attempt
    }
}

#[given(
    regex = r"^(?:a profile with a per-attempt limit of 4 and a task with 3 left|a task with 3 left of its budget and a per-attempt limit of 4), in the team's budget unit$"
)]
async fn three_left(w: &mut PlowWorld) {
    w.budget_task(3, 4, 0).await;
}

#[when("the driver calls createAttempt for the task")]
async fn create_for_task(w: &mut PlowWorld) {
    w.vars.insert(
        "register-before".into(),
        w.recorder.count("registerAttempt").to_string(),
    );
    w.vars
        .insert("runs-before".into(), w.core_runs_started().to_string());
    w.create_attempt("code", &["1.1"], json!({})).await;
}

#[then("plow answers 201 with an attempt whose key budget is 3")]
async fn key_budget_3(w: &mut PlowWorld) {
    let r = w.last().clone();
    r.assert_status(201);
    assert_eq!(
        r.field("/keyBudget").and_then(Value::as_f64),
        Some(3.0),
        "{}",
        r.describe()
    );
}

#[given("a task with nothing left of its budget")]
async fn nothing_left(w: &mut PlowWorld) {
    w.budget_task(0, 4, 0).await;
}

#[given("a team with a daily ceiling of 100, a charged spend of 60 today, and two running attempts with budgets of 16 each whose spend is not yet charged")]
async fn ceiling_100(w: &mut PlowWorld) {
    w.budget_task(1000, 60, 0).await;
    w.charged_attempt(60.0).await;
    for _ in 0..2 {
        w.budget_task(1000, 16, 0).await;
        w.running_attempt_of_task().await;
    }
}

#[when("the driver calls createAttempt for an attempt with a budget of 10 and a model patch check of 2")]
async fn create_10_plus_2(w: &mut PlowWorld) {
    w.budget_task(1000, 10, 2).await;
    w.create_attempt("code", &["1.1"], json!({})).await;
}

#[given("a team 10 below its daily ceiling")]
async fn ten_below(w: &mut PlowWorld) {
    w.budget_task(1000, 90, 0).await;
    w.charged_attempt(90.0).await;
}

#[when("two drivers call createAttempt at the same moment, each for an attempt with a budget of 8")]
async fn two_at_once(w: &mut PlowWorld) {
    let mut tasks = Vec::new();
    for _ in 0..2 {
        w.budget_task(1000, 8, 0).await;
        tasks.push(w.var("task"));
    }
    let base = w.core().await.expect("the core runs");
    let calls: Vec<_> = tasks
        .iter()
        .enumerate()
        .map(|(i, t)| {
            let caller: Caller = w.team_ci(json!({}));
            let http = w.http.clone();
            let base = base.clone();
            let path = format!("/v1/tasks/{t}/attempts");
            let body =
                json!({ "kind": "code", "units": ["1.1"], "idempotencyKey": format!("race-{i}") });
            async move { api::call(&http, &base, "POST", &path, Some(&body), &caller).await }
        })
        .collect();
    let answers = futures::future::join_all(calls).await;
    for (i, a) in answers.into_iter().enumerate() {
        w.responses.push((format!("driver {i}"), a));
    }
}

#[then("one call is answered 201 and the other 422 with the code budget_exceeded")]
async fn one_and_one(w: &mut PlowWorld) {
    let statuses: Vec<(u16, Option<String>)> = w
        .responses
        .iter()
        .map(|(_, r)| (r.status, r.code().map(str::to_string)))
        .collect();
    let created = statuses.iter().filter(|(s, _)| *s == 201).count();
    let refused = statuses
        .iter()
        .filter(|(s, c)| *s == 422 && c.as_deref() == Some("budget_exceeded"))
        .count();
    assert!(
        created == 1 && refused == 1,
        "the two calls were answered {:?}",
        w.responses
            .iter()
            .map(|(n, r)| format!("{n}: {}", r.describe()))
            .collect::<Vec<_>>()
    );
}

#[given("a finished attempt of the team whose spend sluice has not reported yet")]
async fn unknown_spend(w: &mut PlowWorld) {
    w.sluice.with(|s| s.spend_unknown = true);
    w.take_task().await;
    let attempt = w.start_attempt("code", &["1.1"]).await;
    let run = w.core_run(&attempt, "attempt").await;
    w.finish_attempt_run(
        &run.id,
        &artifact(
            Some(w.patch(&[("src/thing.rs", "pub fn u() {}")])),
            report("patch"),
        ),
    );
    w.get_attempt(&attempt).await;
}

#[when("the driver calls createAttempt for another task of the same team")]
async fn create_other_task(w: &mut PlowWorld) {
    w.fresh_task_with("").await;
    w.vars.insert(
        "register-before".into(),
        w.recorder.count("registerAttempt").to_string(),
    );
    w.create_attempt("code", &["1.1"], json!({})).await;
}

#[then("plow registers the attempt with the gateway with a key budget of 3 before it starts the attempt's CI run")]
async fn registered_before_run(w: &mut PlowWorld) {
    let reg = w.recorder.of("registerAttempt");
    let reg = reg
        .last()
        .unwrap_or_else(|| panic!("the attempt was not registered with the gateway"));
    let amount = reg
        .args
        .pointer("/registration/budget/amount")
        .and_then(Value::as_str)
        .unwrap_or("");
    assert!(
        amount.parse::<f64>().ok() == Some(3.0),
        "the attempt was registered with the key budget {amount:?}, not 3"
    );
    let start = w
        .recorder
        .of("startRun")
        .into_iter()
        .find(|c| c.args.get("run") == Some(&json!("attempt")));
    let start = start.unwrap_or_else(|| panic!("the attempt's CI run was not started"));
    assert!(
        reg.seq < start.seq,
        "the CI run was started before the attempt was registered"
    );
}

#[then("plow answers 201, and gets the attempt's ticket from the gateway only once that run has proved itself")]
async fn ticket_after_proof(w: &mut PlowWorld) {
    w.last().clone().assert_status(201);
    let attempt = w.last().str_field("/id");
    w.vars.insert("attempt".into(), attempt.clone());
    assert_eq!(
        w.recorder.count("createTicket"),
        0,
        "a ticket was minted before the run proved itself"
    );
    w.claim_attempt_ticket(&attempt).await;
    let prove = w.recorder.first("proveRun").unwrap_or(u64::MAX);
    let ticket = w
        .recorder
        .first("createTicket")
        .unwrap_or_else(|| panic!("no ticket was minted after the proof"));
    assert!(
        prove < ticket,
        "the ticket was minted before the run's proof was checked"
    );
}

#[given("an attempt whose CI job ended long before its timeout")]
async fn job_ended_early(w: &mut PlowWorld) {
    w.take_task().await;
    let attempt = w.start_attempt("code", &["1.1"]).await;
    let (r, ticket) = w.receive_inputs(&attempt).await;
    assert_eq!(r.status, 200, "{}", r.describe());
    assert!(
        w.sluice.exchange(&ticket, true).is_some(),
        "the attempt edge bought no key with the ticket"
    );
    let run = w.core_run(&attempt, "attempt").await;
    w.finish_attempt_run(
        &run.id,
        &artifact(
            Some(w.patch(&[("src/thing.rs", "pub fn e() {}")])),
            report("patch"),
        ),
    );
}

#[when("plow records that the job has ended")]
async fn records_job_end(w: &mut PlowWorld) {
    let attempt = w.var("attempt");
    w.get_attempt(&attempt).await;
}

#[then("plow revokes the attempt's key on the gateway")]
async fn revokes_key(w: &mut PlowWorld) {
    let attempt = w.var("attempt");
    let revoked = w
        .recorder
        .of("revokeAttemptKey")
        .iter()
        .any(|c| c.args.get("attemptId") == Some(&json!(attempt)));
    assert!(revoked, "the attempt's key was not revoked on the gateway");
}

#[then("nothing more can be spent with it")]
async fn key_dead(w: &mut PlowWorld) {
    let attempt = w.var("attempt");
    assert!(
        !w.sluice.key_works(&attempt),
        "the attempt's key still spends"
    );
}

#[given("a team whose monthly budget on the gateway has nothing left")]
async fn monthly_spent(w: &mut PlowWorld) {
    w.sluice.with(|s| s.refuse_registrations = true);
    w.take_task().await;
}

#[when(
    "the driver calls createAttempt for one of its tasks and the gateway refuses the registration"
)]
async fn create_refused_registration(w: &mut PlowWorld) {
    w.vars
        .insert("runs-before".into(), w.core_runs_started().to_string());
    w.vars.insert("register-before".into(), "0".into());
    w.create_attempt("code", &["1.1"], json!({})).await;
    assert!(
        w.recorder.count("registerAttempt") > 0,
        "the core never asked the gateway to register the attempt"
    );
    // A registration the gateway refused registered nothing.
    w.vars.insert(
        "register-before".into(),
        w.recorder.count("registerAttempt").to_string(),
    );
}

#[given("a gateway whose admin side does not answer")]
async fn gateway_down(w: &mut PlowWorld) {
    w.take_task().await;
    w.sluice.with(|s| s.down = true);
    w.vars.insert("register-before".into(), "0".into());
}

#[given("a team with a monthly budget of 1000 and 790 spent this month, in the team's budget unit, and the default thresholds")]
async fn alert_threshold(_w: &mut PlowWorld) {
    panic!(
        "BLOCKED: plow alerts the team on its chat channel (PLOW-BUDGETS, PLOW-WAITING), and no port, \
         contract or fake names how the core reaches a chat channel; see docs/testing/test-design.md"
    );
}
