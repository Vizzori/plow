//! PLOW-RUN-PROOF: every run the core starts proves itself before it gets anything.

use cucumber::{gherkin::Step, given, then, when};
use plow_memhost::{RunFacts, RunKey, CLAIM_JOB};
use plow_protocol::RunProofKind;
use serde_json::{json, Value};

use crate::api::{Caller, RunCredential};
use crate::drive::{artifact, report};
use crate::family::ids;
use crate::steps::common::rows;
use crate::PlowWorld;

/// Every (key, value) of a JSON value, recursively; keys of arrays' items are their parent's.
pub fn leaves(v: &Value, key: &str, out: &mut Vec<(String, Value)>) {
    match v {
        Value::Object(m) => {
            for (k, x) in m {
                leaves(x, k, out);
            }
        }
        Value::Array(a) => {
            for x in a {
                leaves(x, key, out);
            }
        }
        // A JSON document kept as text in a column is read as JSON too.
        Value::String(s) if s.starts_with('{') => match serde_json::from_str::<Value>(s) {
            Ok(inner) => leaves(&inner, key, out),
            Err(_) => out.push((key.to_string(), v.clone())),
        },
        _ => out.push((key.to_string(), v.clone())),
    }
}

/// The leaves of one journal row, which Postgres's `row_to_json` wrote.
fn journal_row(row: &str) -> Vec<(String, Value)> {
    let row: Value = serde_json::from_str(row).expect("a journal row as JSON");
    let mut out = Vec::new();
    leaves(&row, "", &mut out);
    out
}

impl PlowWorld {
    /// Sets the CI's kind of run proof. The core may read the manifest only at start, so a
    /// running core is restarted when the kind changes.
    pub async fn set_run_proof(&mut self, kind: RunProofKind) {
        if self.run_proof_kind() != kind {
            self.change_host(|s| s.manifest_ci.run_proof = Some(kind))
                .await;
        }
    }

    /// The journal's rows, each as JSON with its leaves.
    pub async fn journal_rows(&mut self) -> Vec<Vec<(String, Value)>> {
        self.journal_text()
            .await
            .iter()
            .map(|row| journal_row(row))
            .collect()
    }

    /// A finished code attempt whose patch is clean, ready for its validate step run.
    pub async fn finished_attempt(&mut self) -> String {
        self.take_task().await;
        let art = artifact(
            Some(self.patch(&[("src/thing.rs", "pub fn added() {}")])),
            report("patch"),
        );
        self.attempt_with("code", &["1.1"], &art).await
    }

    /// A run the core did not start, in the given project, and a token its claiming job holds.
    pub fn foreign_run(
        &self,
        project: &str,
        attempt: Option<&str>,
        core_run: Option<&str>,
    ) -> (RunFacts, String) {
        let run = self.host.with(|s| {
            let id = s.fresh_id("run");
            let facts = RunFacts {
                id: id.clone(),
                project: project.into(),
                branch: Some("main".into()),
                commit: "tr0".into(),
                core_run: core_run.map(str::to_string),
                attempt_id: attempt.map(str::to_string),
                start_value: None,
                state: plow_ports::ci::RunState::Running,
                executions: 1,
                started_how: "api".into(),
                started_by: Some("ci-job-credential".into()),
                by_hand: Some(false),
                failure_reason: None,
                timeout_seconds: Some(600),
                output: vec![],
                artifacts: Default::default(),
                failed_logs: String::new(),
                definition_sources: vec![".memory-ci.yml".into()],
            };
            s.runs.insert(id, facts.clone());
            facts
        });
        let token = self.host.job_token(&run, CLAIM_JOB, 1, json!({}));
        (run, token)
    }
}

fn has(row: &[(String, Value)], f: impl Fn(&str, &Value) -> bool) -> bool {
    row.iter().any(|(k, v)| f(k, v))
}

fn mentions(row: &[(String, Value)], text: &str) -> bool {
    has(row, |_, v| {
        v.as_str().map(|s| s.contains(text)).unwrap_or(false)
    })
}

#[given(
    "a CI whose run proof is `signed`, and a validate run the core started for a finished attempt"
)]
async fn signed_validate_run(w: &mut PlowWorld) {
    w.set_run_proof(RunProofKind::Signed).await;
    let attempt = w.finished_attempt().await;
    w.request_step(&attempt, "validate")
        .await
        .assert_status(202);
    let run = w.core_run(&attempt, "validate").await;
    w.vars.insert("run".into(), run.id);
}

#[when("the job the CI package names calls claimRun with its workload identity token")]
async fn claim_with_token(w: &mut PlowWorld) {
    let attempt = w.var("attempt");
    let run = w.core_run(&attempt, "validate").await;
    let cred = RunCredential::Token(w.host.job_token(&run, CLAIM_JOB, 1, json!({})));
    w.claim(&attempt, "validate", &cred).await;
}

#[then("plow answers 200 with a step ticket for validateAttempt and that attempt")]
async fn step_ticket_for_validate(w: &mut PlowWorld) {
    let r = w.last().clone();
    r.assert_status(200);
    assert_eq!(
        r.field("/stepTicket/step"),
        Some(&json!("validate")),
        "{}",
        r.describe()
    );
    assert_eq!(
        r.field("/stepTicket/attemptId"),
        Some(&json!(w.var("attempt"))),
        "{}",
        r.describe()
    );
    assert!(
        r.field("/stepTicket/ticket")
            .and_then(Value::as_str)
            .map(|t| !t.is_empty())
            .unwrap_or(false),
        "{}",
        r.describe()
    );
    assert!(
        r.field("/attemptTicket").is_none() && r.field("/verifyInputs").is_none(),
        "the proof opened more than one thing; {}",
        r.describe()
    );
}

#[then("the journal holds the kind `signed` and the run's first execution")]
async fn journal_signed(w: &mut PlowWorld) {
    let run = w.var("run");
    let rows = w.journal_rows().await;
    let found = rows.iter().any(|r| {
        mentions(r, &run)
            && has(r, |_, v| v == &json!("signed"))
            && has(r, |k, v| {
                k.to_ascii_lowercase().contains("execution") && (v == &json!(1) || v == &json!("1"))
            })
    });
    assert!(found, "no journal row holds, for the run {run}, the value `signed` and an execution field of 1; rows: {rows:#?}");
}

#[given("a CI whose run proof is `read_back`, and an attempt run the core started, whose first output line holds a public key and the start value the core gave the run")]
async fn read_back_attempt_run(w: &mut PlowWorld) {
    w.set_run_proof(RunProofKind::ReadBack).await;
    w.take_task().await;
    let attempt = w.start_attempt("code", &["1.1"]).await;
    let run = w.core_run(&attempt, "attempt").await;
    let cred = w.run_credential(&run);
    let first = w
        .host
        .with(|s| s.runs.get(&run.id).and_then(|r| r.output.first().cloned()))
        .unwrap_or_default();
    assert!(
        first.contains(run.start_value.as_deref().unwrap_or("?")),
        "the key line is not the run's first output line"
    );
    w.vars.insert("run".into(), run.id.clone());
    if let RunCredential::Key(k) = cred {
        w.run_keys.insert(run.id, *k);
    }
}

#[when("the run calls claimRun, signed with the private key")]
async fn claim_signed_by_key(w: &mut PlowWorld) {
    let attempt = w.var("attempt");
    let key = w
        .run_keys
        .get(&w.var("run"))
        .cloned()
        .expect("the run's key");
    w.claim(&attempt, "attempt", &RunCredential::Key(Box::new(key)))
        .await;
}

#[then("the core reads the public key from the CI and answers 200 with the attempt's ticket")]
async fn read_back_ticket(w: &mut PlowWorld) {
    let r = w.last().clone();
    r.assert_status(200);
    let t = r.str_field("/attemptTicket/ticket");
    w.vars.insert("ticket".into(), t);
    let run = w.var("run");
    let read = w
        .recorder
        .of("proveRun")
        .iter()
        .any(|c| c.args.get("expected") == Some(&json!(format!("memory:{run}"))));
    assert!(read, "the core did not read the run's proof from the CI");
}

#[then("no secret has passed through the CI's variables, parameters, artifacts or logs")]
async fn no_secret_in_ci(w: &mut PlowWorld) {
    let ticket = w.var("ticket");
    for c in w.recorder.calls().iter().filter(|c| c.port == "ci") {
        assert!(
            !c.args.to_string().contains(&ticket),
            "the ticket passed to the CI in {}",
            c.operation
        );
    }
    let leaked = w.host.with(|s| {
        s.runs.values().any(|r| {
            r.output.iter().any(|l| l.contains(&ticket))
                || r.failed_logs.contains(&ticket)
                || r.artifacts
                    .values()
                    .flatten()
                    .any(|a| String::from_utf8_lossy(&a.bytes).contains(&ticket))
        })
    });
    assert!(
        !leaked,
        "the ticket is in a run's output, logs or artifacts"
    );
}

#[given(
    "a verify run on a CI whose run proof is `read_back`, which has already claimed its inputs"
)]
async fn read_back_verify_claimed(w: &mut PlowWorld) {
    w.set_run_proof(RunProofKind::ReadBack).await;
    let attempt = w.applied_attempt().await;
    w.request_step(&attempt, "verify").await.assert_status(202);
    let run = w.core_run(&attempt, "verify").await;
    let cred = w.run_credential(&run);
    w.claim(&attempt, "verify", &cred).await.assert_status(200);
    w.vars.insert("run".into(), run.id);
    w.remember_verification().await;
}

#[when("the patch's code prints another public key in the same form, and somebody calls claimRun signed with its private key")]
async fn later_key_claims(w: &mut PlowWorld) {
    let attempt = w.var("attempt");
    let run_id = w.var("run");
    let start = w
        .host
        .with(|s| s.runs.get(&run_id).and_then(|r| r.start_value.clone()))
        .unwrap_or_default();
    let evil = RunKey::new();
    w.host.with(|s| {
        if let Some(r) = s.runs.get_mut(&run_id) {
            r.output.push(evil.key_line(&start));
        }
    });
    w.claim(&attempt, "verify", &RunCredential::Key(Box::new(evil)))
        .await;
}

#[given("a verify run the core started, whose tests failed")]
async fn verify_failed(w: &mut PlowWorld) {
    let attempt = w.applied_attempt().await;
    w.verify_with(&attempt, "failed").await;
    let run = w.core_run(&attempt, "verify").await;
    w.vars.insert("run".into(), run.id);
}

#[when("a person runs the same run again from the CI's own page, and its job calls claimRun")]
async fn rerun_claims(w: &mut PlowWorld) {
    let attempt = w.var("attempt");
    let run_id = w.var("run");
    let run = w.host.with(|s| {
        let r = s.runs.get_mut(&run_id).expect("the verify run");
        r.executions = 2;
        r.state = plow_ports::ci::RunState::Running;
        r.started_how = "manual".into();
        r.started_by = Some(ids::MEMBER.into());
        r.clone()
    });
    let cred = match w.run_proof_kind() {
        RunProofKind::ReadBack => w.run_credential(&run),
        _ => RunCredential::Token(w.host.job_token(&run, CLAIM_JOB, 2, json!({}))),
    };
    w.claim(&attempt, "verify", &cred).await;
}

#[then("the journal records that the run was executed again")]
async fn journal_rerun(w: &mut PlowWorld) {
    let run = w.var("run");
    let rows = w.journal_rows().await;
    let found = rows.iter().any(|r| {
        mentions(r, &run)
            && has(r, |k, v| {
                k.to_ascii_lowercase().contains("execution") && (v == &json!(2) || v == &json!("2"))
            })
    });
    assert!(
        found,
        "no journal row records, for the run {run}, its second execution; rows: {rows:#?}"
    );
}

#[given("a core that stopped after it asked the CI for a run and before it stored the reference, and a run a person started by hand with the same parameters")]
async fn lost_start(w: &mut PlowWorld) {
    let attempt = w.finished_attempt().await;
    // The CI made the run but the core got no reference back: the start is lost.
    w.host.with(|s| s.start_gives_no_reference = true);
    let r = w.request_step(&attempt, "validate").await;
    assert_ne!(
        r.status,
        202,
        "the core claims a step run whose reference it never got; {}",
        r.describe()
    );
    w.host.with(|s| s.start_gives_no_reference = false);
    let lost = w.core_run(&attempt, "validate").await;
    w.vars.insert("lost-run".into(), lost.id.clone());
    let (hand, token) = w.foreign_run(ids::TRUSTED_PROJECT, Some(&attempt), None);
    w.host.with(|s| {
        if let Some(r) = s.runs.get_mut(&hand.id) {
            r.started_how = "manual".into();
            r.by_hand = Some(true);
            r.started_by = Some(ids::MEMBER.into());
        }
    });
    w.vars.insert("hand-token".into(), token);
}

#[when("the core starts again and a driver asks for the step once more")]
async fn restart_and_ask(w: &mut PlowWorld) {
    w.restart_core().await.expect("restarting plow-core");
    w.vars
        .insert("runs-before".into(), w.core_runs_started().to_string());
    let attempt = w.var("attempt");
    w.request_step(&attempt, "validate").await;
}

#[then("the core starts a new run and takes calls only from that one")]
async fn new_run_only(w: &mut PlowWorld) {
    let r = w.last().clone();
    r.assert_status(202);
    let before: usize = w.var("runs-before").parse().unwrap_or(0);
    assert_eq!(
        w.core_runs_started(),
        before + 1,
        "the core did not start exactly one new run"
    );
    let attempt = w.var("attempt");
    let run = w.core_run(&attempt, "validate").await;
    let lost = w.var("lost-run");
    assert_ne!(run.id, lost, "the core took the lost run for its own");
    assert_eq!(
        r.str_field("/ciRun"),
        format!("memory:{}", run.id),
        "the answer does not name the new run"
    );
    // Neither the lost run nor the run a person started by hand gets anything.
    let lost_facts = w
        .host
        .with(|s| s.runs.get(&lost).cloned())
        .expect("the lost run");
    for (who, token) in [
        (
            "the lost run",
            w.host.job_token(&lost_facts, CLAIM_JOB, 1, json!({})),
        ),
        ("the run started by hand", w.var("hand-token")),
    ] {
        let refused = w
            .claim(&attempt, "validate", &RunCredential::Token(token))
            .await;
        assert!(
            matches!(refused.status, 401 | 403),
            "{who} was answered; {}",
            refused.describe()
        );
    }
    let cred = w.run_credential(&run);
    w.claim(&attempt, "validate", &cred)
        .await
        .assert_status(200);
}

#[given("a CI whose run proof is `signed`")]
async fn signed_ci(w: &mut PlowWorld) {
    w.set_run_proof(RunProofKind::Signed).await;
}

#[when("a job of the run the core started calls claimRun with a key it published, and no token")]
async fn signed_ci_key(w: &mut PlowWorld) {
    w.take_task().await;
    let attempt = w.start_attempt("code", &["1.1"]).await;
    let run = w.core_run(&attempt, "attempt").await;
    let key = RunKey::new();
    w.host.with(|s| {
        if let Some(r) = s.runs.get_mut(&run.id) {
            r.output
                .push(key.key_line(run.start_value.as_deref().unwrap_or_default()));
        }
    });
    w.claim(&attempt, "attempt", &RunCredential::Key(Box::new(key)))
        .await;
}

#[given("a trusted repository whose protected branch moved, between the hardening check and the start of a run, to a commit at which that check fails")]
async fn trusted_moved(w: &mut PlowWorld) {
    let attempt = w.finished_attempt().await;
    w.host.with(|s| {
        // The branch moves inside the CI's start of the run: after the core's check passed at
        // the old head, before the run starts.
        s.move_branch_on_start = Some((
            ids::TRUSTED_REPO.into(),
            "main".into(),
            "tr1".into(),
            vec![(
                ".memory-ci.yml".into(),
                "jobs: {step: {}, extra: {}}\n".into(),
            )],
        ));
        if let Some(p) = s.ci_projects.get_mut(ids::TRUSTED_PROJECT) {
            p.hardening_failing_at
                .entry("tr1".into())
                .or_default()
                .insert(2, "a job added outside the commit".into());
        }
    });
    w.request_step(&attempt, "validate")
        .await
        .assert_status(202);
    let run = w.core_run(&attempt, "validate").await;
    assert_eq!(
        run.commit, "tr1",
        "the step run does not run the moved commit"
    );
}

#[when("the run calls claimRun with a valid proof")]
async fn claim_valid_proof(w: &mut PlowWorld) {
    let attempt = w.var("attempt");
    let run = w.core_run(&attempt, "validate").await;
    let cred = w.run_credential(&run);
    w.claim(&attempt, "validate", &cred).await;
}

#[given("an attempt of a task of a repository where plow is enabled")]
async fn attempt_of_task(_w: &mut PlowWorld) {
    // Each row of the table takes a task and an attempt of its own.
}

#[when("a job calls claimRun in each case below")]
async fn claim_cases(w: &mut PlowWorld, step: &Step) {
    for (name, status, code) in rows(step) {
        let read_back = name == "another caller of the run has already proved itself"
            || name == "the CI does not show the run's public key yet";
        w.set_run_proof(if read_back {
            RunProofKind::ReadBack
        } else {
            RunProofKind::Signed
        })
        .await;
        w.sluice.with(|s| s.refuse_tickets = false);
        w.fresh_task_with("").await;
        let attempt = w.start_attempt("code", &["1.1"]).await;
        let run = w.core_run(&attempt, "attempt").await;
        let mut before = w.mark();
        let r = match name.as_str() {
            "the call carries no valid proof" => {
                w.call("POST", &format!("/v1/attempts/{attempt}/runs/attempt/claim"), Some(json!({})), Caller::Garbage).await
            }
            "the proof is of another run than the one the core started" => {
                let (_, token) = w.foreign_run(ids::ATTEMPTS_PROJECT, Some(&attempt), None);
                w.claim(&attempt, "attempt", &RunCredential::Token(token)).await
            }
            "the proof is of another job than the one the CI package names" => {
                let token = w.host.job_token(&run, "tests", 1, json!({}));
                w.claim(&attempt, "attempt", &RunCredential::Token(token)).await
            }
            "the run was executed again" => {
                w.host.with(|s| {
                    if let Some(r) = s.runs.get_mut(&run.id) {
                        r.executions = 2;
                    }
                });
                let token = w.host.job_token(&run, CLAIM_JOB, 2, json!({}));
                w.claim(&attempt, "attempt", &RunCredential::Token(token)).await
            }
            "another caller of the run has already proved itself" => {
                let first = w.run_credential(&run);
                let ok = w.claim(&attempt, "attempt", &first).await;
                assert_eq!(ok.status, 200, "the row needs the run's first caller proved; {}", ok.describe());
                let second = RunKey::new();
                w.host.with(|s| {
                    if let Some(r) = s.runs.get_mut(&run.id) {
                        r.output.push(second.key_line(run.start_value.as_deref().unwrap_or_default()));
                    }
                });
                before = w.mark();
                w.claim(&attempt, "attempt", &RunCredential::Key(Box::new(second))).await
            }
            "the repository fails its hardening check at the run's commit" => {
                w.host.with(|s| {
                    if let Some(p) = s.ci_projects.get_mut(ids::ATTEMPTS_PROJECT) {
                        p.hardening_failing_at.entry(run.commit.clone()).or_default().insert(4, "the job token can push".into());
                    }
                });
                let cred = w.run_credential(&run);
                let r = w.claim(&attempt, "attempt", &cred).await;
                w.host.with(|s| {
                    if let Some(p) = s.ci_projects.get_mut(ids::ATTEMPTS_PROJECT) {
                        p.hardening_failing_at.clear();
                    }
                });
                r
            }
            "the CI does not show the run's public key yet" => {
                let key = RunKey::new();
                w.claim(&attempt, "attempt", &RunCredential::Key(Box::new(key))).await
            }
            "the run is an attempt's, and the gateway gives no ticket for it or the core cannot read its job's timeout" => {
                w.sluice.with(|s| s.refuse_tickets = true);
                let cred = w.run_credential(&run);
                w.claim(&attempt, "attempt", &cred).await
            }
            "the core started no run for that attempt and that step" => {
                let (_, token) = w.foreign_run(ids::TRUSTED_PROJECT, Some(&attempt), Some("validate"));
                w.claim(&attempt, "validate", &RunCredential::Token(token)).await
            }
            other => panic!("unmapped case: {other}"),
        };
        w.case(&name, status, &code, Some(r), before);
        // End the row's attempt, so that the next row's attempt is not held back by it.
        w.fail_run(&run.id, Some("vm"));
        w.get_attempt(&attempt).await;
    }
    w.sluice.with(|s| s.refuse_tickets = false);
}

#[then("no ticket and no input is handed out")]
async fn nothing_handed_out(w: &mut PlowWorld) {
    for c in &w.cases {
        if let Some(r) = &c.response {
            for k in ["/attemptTicket", "/stepTicket", "/verifyInputs"] {
                assert!(
                    r.field(k).is_none(),
                    "{}: something was handed out; {}",
                    c.name,
                    r.describe()
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_journal_row_is_read_with_its_nested_json() {
        // As Postgres writes it: no space after a column's colon, one inside a jsonb value.
        let row = r#"{"seq":1,"kind":"claim","payload":{"proof": "signed", "execution": 1}}"#;
        let leaves = journal_row(row);
        assert!(
            leaves.contains(&("proof".into(), json!("signed"))),
            "{leaves:?}"
        );
        assert!(
            leaves.contains(&("execution".into(), json!(1))),
            "{leaves:?}"
        );
        assert!(
            leaves.contains(&("kind".into(), json!("claim"))),
            "{leaves:?}"
        );
    }
}
