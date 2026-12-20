//! Drives a task through the steps API, black-box, the way a driver and the runs the core
//! starts would, so that a scenario's Given can reach the state it names. Every arrangement
//! goes through openapi.yaml and through the facts the fakes hold; none writes to the journal.

use plow_memhost::{ArtifactFact, RunFacts, RunKey, CLAIM_JOB};
use plow_ports::ci::RunState;
use plow_protocol::artifacts::{self, AttemptArtifact, AttemptReport, VerifyArtifact};
use plow_protocol::RunProofKind;
use serde_json::{json, Value};
use std::time::Duration;

use crate::api::{Caller, Response, RunCredential};
use crate::family::ids;
use crate::PlowWorld;

pub fn report(outcome: &str) -> AttemptReport {
    AttemptReport {
        schema: artifacts::REPORT_SCHEMA.into(),
        outcome: outcome.into(),
        block: None,
        detail: None,
        failing_tests: vec![],
        unit_steps: vec!["1.1".into()],
        pull_request_description: None,
        denials: vec![],
        probes: vec![],
        findings: vec![],
    }
}

pub fn artifact(patch: Option<String>, report: AttemptReport) -> AttemptArtifact {
    AttemptArtifact {
        schema: artifacts::ATTEMPT_SCHEMA.into(),
        patch,
        report,
    }
}

pub fn sha256_hex(b: &[u8]) -> String {
    use sha2::Digest;
    plow_memhost::issuer::hex(&sha2::Sha256::digest(b))
}

impl PlowWorld {
    /// A patch in git's form that writes each `(path, content)` at the task's base: a new file,
    /// or a whole-file replacement with the base's lines as context (`git apply` takes it).
    pub fn patch(&self, files: &[(&str, &str)]) -> String {
        let base = self
            .vars
            .get("base")
            .cloned()
            .unwrap_or_else(|| ids::BASE.into());
        let tree = self
            .host
            .with(|s| {
                s.repos
                    .get(ids::REPO)
                    .and_then(|r| r.files.get(&base).cloned())
            })
            .unwrap_or_default();
        plow_memhost::patch::make(&tree, files)
    }

    pub fn run_proof_kind(&self) -> RunProofKind {
        self.host.with(|s| s.manifest_ci.run_proof())
    }

    /// The run the core started for an attempt and a run kind (`attempt`, `validate`, `apply`,
    /// `verify`, `merge`), the newest first; waits briefly for the core's `startRun`.
    pub async fn core_run(&self, attempt: &str, run: &str) -> RunFacts {
        for _ in 0..50 {
            let found = self.host.with(|s| {
                s.core_runs()
                    .into_iter()
                    .rev()
                    .find(|r| {
                        r.attempt_id.as_deref() == Some(attempt)
                            && r.core_run.as_deref() == Some(run)
                    })
                    .cloned()
            });
            if let Some(r) = found {
                return r;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        panic!("the core started no {run} run for the attempt {attempt}: startRun never reached the CI");
    }

    /// The credential of the job the CI package names in a run the core started, at the CI's
    /// kind of run proof. At `read_back` the job makes a key and publishes its line first.
    pub fn run_credential(&self, run: &RunFacts) -> RunCredential {
        match self.run_proof_kind() {
            RunProofKind::ReadBack => {
                let key = RunKey::new();
                let line = key.key_line(run.start_value.as_deref().unwrap_or_default());
                self.host.with(|s| {
                    if let Some(r) = s.runs.get_mut(&run.id) {
                        r.output.push(line);
                    }
                });
                RunCredential::Key(Box::new(key))
            }
            _ => RunCredential::Token(self.host.job_token(run, CLAIM_JOB, 1, json!({}))),
        }
    }

    pub async fn claim(&mut self, attempt: &str, run: &str, cred: &RunCredential) -> Response {
        self.call(
            "POST",
            &format!("/v1/attempts/{attempt}/runs/{run}/claim"),
            Some(json!({})),
            Caller::Run {
                proof: cred.clone(),
                step_ticket: None,
            },
        )
        .await
    }

    /// createAttempt from the team's CI.
    pub async fn create_attempt(&mut self, kind: &str, units: &[&str], extra: Value) -> Response {
        let task = self.var("task");
        let key = format!("key-{}", rand::random::<u32>());
        let mut body = json!({ "kind": kind, "units": units, "idempotencyKey": key });
        if let (Some(b), Some(e)) = (body.as_object_mut(), extra.as_object()) {
            for (k, v) in e {
                b.insert(k.clone(), v.clone());
            }
        }
        let caller = self.team_ci(json!({}));
        self.call(
            "POST",
            &format!("/v1/tasks/{task}/attempts"),
            Some(body),
            caller,
        )
        .await
    }

    /// Starts a plan, tests or code attempt and keeps its id as `attempt`.
    pub async fn start_attempt(&mut self, kind: &str, units: &[&str]) -> String {
        let r = self.create_attempt(kind, units, json!({})).await;
        assert_eq!(
            r.status,
            201,
            "the arrangement needs an attempt; {}",
            r.describe()
        );
        let id = r.str_field("/id");
        self.vars.insert("attempt".into(), id.clone());
        id
    }

    /// The attempt's run proves itself and claims its attempt ticket, as `plow attempt-run`.
    pub async fn claim_attempt_ticket(&mut self, attempt: &str) -> String {
        let run = self.core_run(attempt, "attempt").await;
        let cred = self.run_credential(&run);
        let r = self.claim(attempt, "attempt", &cred).await;
        assert_eq!(
            r.status,
            200,
            "the attempt's run could not claim its ticket; {}",
            r.describe()
        );
        let t = r.str_field("/attemptTicket/ticket");
        self.vars.insert("ticket".into(), t.clone());
        t
    }

    /// The attempt's job ends on the CI and leaves its artifact.
    pub fn finish_attempt_run(&self, run_id: &str, artifact: &AttemptArtifact) {
        let bytes = serde_json::to_vec(artifact).unwrap_or_default();
        self.host.with(|s| {
            if let Some(r) = s.runs.get_mut(run_id) {
                r.state = RunState::Succeeded;
                r.artifacts.insert(
                    artifacts::ATTEMPT.into(),
                    vec![ArtifactFact {
                        bytes,
                        execution: 1,
                        recorded_digest: None,
                    }],
                );
            }
        });
    }

    /// The attempt's job fails with no artifact, with the reason the CI gives, if any.
    pub fn fail_run(&self, run_id: &str, reason: Option<&str>) {
        self.host.with(|s| {
            if let Some(r) = s.runs.get_mut(run_id) {
                r.state = RunState::Failed;
                r.failure_reason = reason.map(str::to_string);
            }
        });
    }

    pub async fn get_attempt(&mut self, attempt: &str) -> Response {
        let caller = self.team_ci(json!({}));
        self.call("GET", &format!("/v1/attempts/{attempt}"), None, caller)
            .await
    }

    pub async fn get_task(&mut self) -> Response {
        let task = self.var("task");
        let caller = self.team_ci(json!({}));
        self.call("GET", &format!("/v1/tasks/{task}"), None, caller)
            .await
    }

    /// A whole attempt: created, its ticket claimed, its inputs fetched, its job ended with this
    /// artifact, and its end read by the driver.
    pub async fn attempt_with(
        &mut self,
        kind: &str,
        units: &[&str],
        artifact: &AttemptArtifact,
    ) -> String {
        let (attempt, _) = self.attempt_run_ended(kind, units, artifact).await;
        let r = self.get_attempt(&attempt).await;
        assert_eq!(r.status, 200, "{}", r.describe());
        attempt
    }

    /// An attempt whose run got its inputs and ended with `artifact`, before anything asked the
    /// core about it. Gives the attempt and its run. Keeps the patch's SHA-256 as `patch-digest`.
    pub async fn attempt_run_ended(
        &mut self,
        kind: &str,
        units: &[&str],
        artifact: &AttemptArtifact,
    ) -> (String, String) {
        if let Some(p) = &artifact.patch {
            self.vars
                .insert("patch-digest".into(), sha256_hex(p.as_bytes()));
        }
        let attempt = self.start_attempt(kind, units).await;
        let ticket = self.claim_attempt_ticket(&attempt).await;
        let r = self.call_inputs(&attempt, Caller::Ticket(ticket)).await;
        assert_eq!(
            r.status,
            200,
            "the attempt's VM got no inputs; {}",
            r.describe()
        );
        let run = self.core_run(&attempt, "attempt").await;
        self.finish_attempt_run(&run.id, artifact);
        (attempt, run.id)
    }

    /// The task's attempt of this kind, the newest one, as getTask lists them.
    pub async fn attempt_of_kind(&mut self, kind: &str) -> Option<String> {
        let t = self.get_task().await;
        let ids: Vec<String> = t
            .field("/attempts")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(|x| {
                        x.as_str()
                            .map(str::to_string)
                            .or_else(|| x.get("id").and_then(Value::as_str).map(str::to_string))
                    })
                    .collect()
            })
            .unwrap_or_default();
        for id in ids.into_iter().rev() {
            let a = self.get_attempt(&id).await;
            if a.field("/kind") == Some(&json!(kind)) {
                return Some(id);
            }
        }
        None
    }

    pub async fn request_step(&mut self, attempt: &str, step: &str) -> Response {
        let caller = self.team_ci(json!({}));
        self.call(
            "POST",
            &format!("/v1/attempts/{attempt}/step-runs"),
            Some(json!({ "step": step })),
            caller,
        )
        .await
    }

    /// A validate, apply or merge step: the driver asks for the step run, the core starts it,
    /// the run proves itself, claims its step ticket and calls the step with both.
    pub async fn run_step(&mut self, attempt: &str, step: &str) -> Response {
        self.run_step_keep(attempt, step).await.2
    }

    /// The same, and the proof and the step ticket the run holds, so that the run can call
    /// again.
    pub async fn run_step_keep(
        &mut self,
        attempt: &str,
        step: &str,
    ) -> (RunCredential, String, Response) {
        let (cred, ticket, args) = self.claim_step(attempt, step).await;
        let r = self.call_step(attempt, step, &cred, &ticket, &args).await;
        (cred, ticket, r)
    }

    /// The driver asks for the step run, the core starts it, and the run proves itself and
    /// claims its step ticket. Gives the proof, the ticket and what the step acts on.
    pub async fn claim_step(
        &mut self,
        attempt: &str,
        step: &str,
    ) -> (RunCredential, String, Value) {
        let r = self.request_step(attempt, step).await;
        assert_eq!(
            r.status,
            202,
            "the core started no {step} step run; {}",
            r.describe()
        );
        let run = self.core_run(attempt, step).await;
        let cred = self.run_credential(&run);
        let claim = self.claim(attempt, step, &cred).await;
        assert_eq!(
            claim.status,
            200,
            "the {step} step run could not claim its ticket; {}",
            claim.describe()
        );
        let ticket = claim.str_field("/stepTicket/ticket");
        let args = claim
            .field("/stepTicket/arguments")
            .cloned()
            .unwrap_or(Value::Null);
        self.vars.insert(format!("{step}-ticket"), ticket.clone());
        self.vars.insert(format!("{step}-run"), run.id.clone());
        (cred, ticket, args)
    }

    /// A step run calls its step with its proof and its step ticket.
    pub async fn call_step(
        &mut self,
        attempt: &str,
        step: &str,
        cred: &RunCredential,
        ticket: &str,
        args: &Value,
    ) -> Response {
        let caller = Caller::Run {
            proof: cred.clone(),
            step_ticket: Some(ticket.to_string()),
        };
        let (path, body) = match step {
            "validate" => (
                format!("/v1/attempts/{attempt}/validation"),
                json!({ "ciRun": args.get("ciRun").cloned().unwrap_or(Value::Null) }),
            ),
            "apply" => (
                format!("/v1/attempts/{attempt}/apply"),
                json!({ "verdict": args.get("verdict").cloned().unwrap_or(Value::Null) }),
            ),
            _ => (
                format!(
                    "/v1/tasks/{}/merge",
                    args.get("taskId")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                ),
                json!({ "pullRequest": args.get("pullRequest").cloned().unwrap_or(Value::Null) }),
            ),
        };
        self.call("POST", &path, Some(body), caller).await
    }

    /// A step as far as the core lets it go: the driver asks for the step run; when the core
    /// refuses at once, that refusal is the step's own (PLOW-STEP-RUNS: a request is refused
    /// with the status and the code the step would give); otherwise the run claims its ticket
    /// and calls the step.
    pub async fn step_as_far_as_it_goes(&mut self, attempt: &str, step: &str) -> Response {
        let r = self.request_step(attempt, step).await;
        if r.status != 202 {
            return r;
        }
        let run = self.core_run(attempt, step).await;
        let cred = self.run_credential(&run);
        let claim = self.claim(attempt, step, &cred).await;
        if claim.status != 200 {
            return claim;
        }
        let ticket = claim.str_field("/stepTicket/ticket");
        let args = claim
            .field("/stepTicket/arguments")
            .cloned()
            .unwrap_or(Value::Null);
        self.call_step(attempt, step, &cred, &ticket, &args).await
    }

    /// The verify step run: the core starts it, its first part claims the inputs, and the run
    /// leaves `outcome` for the patch digest it was given. Then the driver reads the attempt.
    pub async fn verify_with(&mut self, attempt: &str, outcome: &str) -> Response {
        self.verify_run_ended(attempt, outcome).await;
        self.get_attempt(attempt).await
    }

    /// The verify step run: the core starts it, its first part claims the inputs, and the run
    /// ends and leaves `outcome` for the patch digest it was given. Nobody reads it yet.
    pub async fn verify_run_ended(&mut self, attempt: &str, outcome: &str) -> String {
        let r = self.request_step(attempt, "verify").await;
        assert_eq!(
            r.status,
            202,
            "the core started no verify run; {}",
            r.describe()
        );
        let run = self.core_run(attempt, "verify").await;
        let cred = self.run_credential(&run);
        let claim = self.claim(attempt, "verify", &cred).await;
        assert_eq!(
            claim.status,
            200,
            "the verify run could not claim its inputs; {}",
            claim.describe()
        );
        let digest = claim.str_field("/verifyInputs/patchDigest");
        let art = VerifyArtifact {
            schema: artifacts::VERIFY_SCHEMA.into(),
            outcome: outcome.into(),
            patch_digest: digest,
            report: format!("tests {outcome}"),
        };
        let bytes = serde_json::to_vec(&art).unwrap_or_default();
        self.host.with(|s| {
            if let Some(r) = s.runs.get_mut(&run.id) {
                r.state = RunState::Succeeded;
                r.artifacts.insert(
                    artifacts::VERIFY.into(),
                    vec![ArtifactFact {
                        bytes,
                        execution: 1,
                        recorded_digest: None,
                    }],
                );
            }
        });
        run.id
    }

    /// A code attempt whose patch passes, validated and applied: the task has a draft pull
    /// request. Needs plumb's model-free checks in the core to go green (FEAT-1 Q19).
    pub async fn applied_attempt(&mut self) -> String {
        self.take_task().await;
        let art = artifact(
            Some(self.patch(&[("src/thing.rs", "pub fn added() {}")])),
            report("patch"),
        );
        let attempt = self.attempt_with("code", &["1.1"], &art).await;
        let v = self.run_step(&attempt, "validate").await;
        assert_eq!(
            v.status,
            200,
            "the arrangement needs a signed verdict; {}",
            v.describe()
        );
        let a = self.run_step(&attempt, "apply").await;
        assert_eq!(
            a.status,
            200,
            "the arrangement needs an applied attempt; {}",
            a.describe()
        );
        self.vars
            .insert("pull-request".into(), a.str_field("/pullRequest"));
        self.vars.insert("commit".into(), a.str_field("/commitSha"));
        attempt
    }

    /// A person merges the task's pull request on the code host, as `merger`, at its head.
    pub fn person_merges(&self, merger: &str) {
        let number = self.var("pull-request");
        self.host.with(|s| {
            let key = (ids::REPO.to_string(), number.clone());
            let base_before = s
                .repos
                .get(ids::REPO)
                .and_then(|r| r.branches.get("main"))
                .map(|b| b.head.clone())
                .unwrap_or_default();
            if let Some(p) = s.pull_requests.get_mut(&key) {
                p.state = plow_ports::code_host::PullRequestState::Merged;
                p.merged_by = Some(merger.into());
                p.merged_head = Some(p.head.clone());
                p.base_head_before = Some(base_before);
            }
            let m = s.fresh_id("m");
            s.commit(ids::REPO, "main", &m, &[]);
        });
    }

    /// Someone approves the task's pull request at its head.
    pub fn approve(&self, approver: &str) {
        let number = self.var("pull-request");
        self.host.with(|s| {
            if let Some(p) = s.pull_requests.get_mut(&(ids::REPO.to_string(), number)) {
                let head = p.head.clone();
                p.approvals.push((approver.into(), Some(head)));
            }
        });
    }

    pub async fn reconcile(&mut self) -> Response {
        let number = self.var("pull-request");
        let caller = self.team_ci(json!({}));
        self.call(
            "POST",
            "/v1/merges",
            Some(json!({ "repository": format!("memory:{}", ids::REPO), "pullRequest": number })),
            caller,
        )
        .await
    }

    /// A person's command given as text with their own token (postCommand).
    pub async fn person_command(
        &mut self,
        person: &str,
        text: &str,
        answer: Option<&str>,
    ) -> Response {
        let task = self.var("task");
        let mut body = json!({
            "repository": format!("memory:{}", ids::REPO),
            "text": text,
            "idempotencyKey": format!("cmd-{}", rand::random::<u32>()),
        });
        if let Some(a) = answer {
            body["answer"] = json!(a);
        }
        let caller = self.person(person);
        self.call(
            "POST",
            &format!("/v1/tasks/{task}/commands"),
            Some(body),
            caller,
        )
        .await
    }

    /// Every row the runtime role can read, as text, for checks of what the journal records.
    pub async fn journal_text(&mut self) -> Vec<String> {
        let db = self.runtime_db().await;
        let tables = db
            .query(
                "SELECT format('%I.%I', table_schema, table_name) FROM information_schema.tables
                 WHERE table_type = 'BASE TABLE' AND table_schema NOT IN ('pg_catalog', 'information_schema')",
                &[],
            )
            .await
            .map(|rows| rows.iter().map(|r| r.get::<_, String>(0)).collect::<Vec<_>>())
            .unwrap_or_default();
        let mut out = Vec::new();
        for t in tables {
            if let Ok(rows) = db
                .query(&format!("SELECT row_to_json(x)::text FROM {t} x"), &[])
                .await
            {
                out.extend(rows.iter().map(|r| r.get::<_, String>(0)));
            }
        }
        out
    }
}
