//! PLOW-VERIFY: the core reads the verify result from the isolated run itself.

use cucumber::{gherkin::Step, given, then, when};
use plow_memhost::ArtifactFact;
use plow_ports::ci::RunState;
use plow_protocol::artifacts::{self, VerifyArtifact};
use serde_json::{json, Value};

use crate::api::{Caller, Response, RunCredential};
use crate::family::{self, ids};
use crate::steps::common::{rows, verification_of};
use crate::PlowWorld;

impl PlowWorld {
    /// An applied attempt in a repository whose profile has no test command.
    pub async fn applied_without_tests(&mut self) -> String {
        self.new_base_profile(
            &family::profile_yaml("").replace("  test: [\"cargo test\"]\n", "  test: []\n"),
        );
        self.applied_attempt().await
    }

    pub fn pull_request_draft(&self) -> bool {
        let number = self.var("pull-request");
        self.host
            .with(|s| s.pr(ids::REPO, &number).map(|p| p.draft))
            .expect("the pull request")
    }

    /// The verify run's artifact leaves `outcome` for `digest`.
    pub fn leave_verify_artifact(&self, run: &str, outcome: &str, digest: &str) {
        let art = VerifyArtifact {
            schema: artifacts::VERIFY_SCHEMA.into(),
            outcome: outcome.into(),
            patch_digest: digest.into(),
            report: format!("tests {outcome}"),
        };
        let bytes = serde_json::to_vec(&art).unwrap_or_default();
        self.host.with(|s| {
            if let Some(r) = s.runs.get_mut(run) {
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
    }
}

#[given("an applied attempt with a signed verdict and a pull request in draft, whose verify run ended and left the outcome passed as its artifact")]
async fn verify_passed_ended(w: &mut PlowWorld) {
    let attempt = w.applied_attempt().await;
    assert!(
        w.pull_request_draft(),
        "the arrangement needs a pull request in draft"
    );
    let run = w.verify_run_ended(&attempt, "passed").await;
    w.vars.insert("verify-run".into(), run);
}

#[then(
    "the core reads the result from the run itself, and plow answers 200 with the attempt verified"
)]
async fn verified_from_run(w: &mut PlowWorld) {
    let r = w.last().clone();
    r.assert_status(200);
    assert_eq!(
        r.field("/state"),
        Some(&json!("verified")),
        "{}",
        r.describe()
    );
    assert_eq!(
        r.field("/verification"),
        Some(&json!("passed")),
        "{}",
        r.describe()
    );
    let run = w.var("verify-run");
    let read = w
        .recorder
        .of("fetchArtifact")
        .iter()
        .any(|c| c.args.get("run") == Some(&json!(format!("memory:{run}"))));
    assert!(read, "the core did not read the verify run's artifact");
}

#[then("the bot-applier marks the pull request ready for review")]
async fn marked_ready(w: &mut PlowWorld) {
    assert!(!w.pull_request_draft(), "the pull request is still a draft");
    assert!(
        w.recorder.count("markReady") > 0,
        "markReady never reached the code host"
    );
}

#[given("an applied attempt with a signed verdict, whose verify run ended and left the outcome failed as its artifact")]
async fn verify_failed_ended(w: &mut PlowWorld) {
    let attempt = w.applied_attempt().await;
    let run = w.verify_run_ended(&attempt, "failed").await;
    w.vars.insert("verify-run".into(), run);
    let before = w.journal_text().await;
    w.vars.insert(
        "journal-before".into(),
        serde_json::to_string(&before).unwrap_or_default(),
    );
}

#[when("the repository's scheduled sweep calls sweepRepository")]
async fn repo_sweep(w: &mut PlowWorld) {
    w.scheduled_sweep().await;
}

#[then("the core reads the result from the run itself and records the attempt's verification as failed")]
async fn failed_from_run(w: &mut PlowWorld) {
    w.last().clone().assert_status(200);
    let run = w.var("verify-run");
    let read = w
        .recorder
        .of("fetchArtifact")
        .iter()
        .any(|c| c.args.get("run") == Some(&json!(format!("memory:{run}"))));
    assert!(read, "the core did not read the verify run's artifact");
    // The sweep itself records the result; getAttempt, which would read the run too, comes
    // only after the journal shows it.
    let attempt = w.var("attempt");
    let before: Vec<String> = serde_json::from_str(&w.var("journal-before")).unwrap_or_default();
    let new: Vec<String> = w
        .journal_text()
        .await
        .into_iter()
        .filter(|r| !before.contains(r))
        .collect();
    assert!(
        new.iter()
            .any(|r| r.contains(&attempt) && r.contains("failed")),
        "the sweep recorded no verify result for {attempt}; new journal rows: {new:#?}"
    );
    let a = w.get_attempt(&attempt).await;
    assert_eq!(
        a.field("/verification"),
        Some(&json!("failed")),
        "{}",
        a.describe()
    );
}

#[then("the unit stays open and the pull request stays a draft")]
async fn unit_open_draft(w: &mut PlowWorld) {
    assert_ne!(
        w.unit_state("1.1").await,
        "done",
        "the unit is done although verify failed"
    );
    assert!(
        w.pull_request_draft(),
        "the pull request left draft although verify failed"
    );
}

#[given("an applied attempt in a repository with no runnable tests")]
async fn applied_no_tests(w: &mut PlowWorld) {
    w.applied_without_tests().await;
}

#[when("the core reads the outcome no_runnable_tests from the attempt's verify run")]
async fn reads_no_tests(w: &mut PlowWorld) {
    let attempt = w.var("attempt");
    w.verify_with(&attempt, "no_runnable_tests").await;
}

#[then("the attempt's verification is needs_person and the task waits for a person")]
async fn needs_person(w: &mut PlowWorld) {
    let attempt = w.var("attempt");
    let a = w.get_attempt(&attempt).await;
    assert_eq!(
        a.field("/verification"),
        Some(&json!("needs_person")),
        "{}",
        a.describe()
    );
    let t = w.get_task().await;
    assert_eq!(
        t.field("/state"),
        Some(&json!("waiting_for_person")),
        "{}",
        t.describe()
    );
    assert_eq!(
        t.field("/waitingFor/kind"),
        Some(&json!("human_verify")),
        "{}",
        t.describe()
    );
}

#[given("a task that waits for a person with the kind human_verify, because its repository has no runnable tests")]
async fn waits_human_verify(w: &mut PlowWorld) {
    let attempt = w.applied_without_tests().await;
    w.verify_with(&attempt, "no_runnable_tests").await;
    let t = w.get_task().await;
    assert_eq!(
        t.field("/waitingFor/kind"),
        Some(&json!("human_verify")),
        "the arrangement needs a human_verify wait; {}",
        t.describe()
    );
}

#[when("a person with write permission who did not request the task and provided none of it calls recordVerification with the outcome passed for the attempt's patch digest")]
async fn lead_records(w: &mut PlowWorld) {
    let attempt = w.var("attempt");
    let digest = w
        .verdict_of(&attempt)
        .await
        .and_then(|v| v.get("patchDigest").cloned())
        .unwrap_or(Value::Null);
    let before = w.journal_text().await;
    w.vars.insert(
        "journal-before".into(),
        serde_json::to_string(&before).unwrap_or_default(),
    );
    let caller = w.person(ids::LEAD);
    w.call(
        "POST",
        &format!("/v1/attempts/{attempt}/verification"),
        Some(json!({ "patchDigest": digest, "outcome": "passed" })),
        caller,
    )
    .await;
}

#[then("plow answers 200 with the attempt verified, and the task is open again")]
async fn verified_open(w: &mut PlowWorld) {
    let r = w.last().clone();
    r.assert_status(200);
    assert_eq!(
        r.field("/state"),
        Some(&json!("verified")),
        "{}",
        r.describe()
    );
    let t = w.get_task().await;
    assert_eq!(t.field("/state"), Some(&json!("open")), "{}", t.describe());
}

#[then("the journal names that person as the one who verified it")]
async fn journal_names_verifier(w: &mut PlowWorld) {
    let attempt = w.var("attempt");
    let before: Vec<String> = serde_json::from_str(&w.var("journal-before")).unwrap_or_default();
    let rows: Vec<String> = w
        .journal_text()
        .await
        .into_iter()
        .filter(|r| !before.contains(r))
        .collect();
    assert!(
        rows.iter()
            .any(|r| r.contains(&attempt) && r.contains(ids::LEAD)),
        "no new journal row names {} as the one who verified {attempt}; new rows: {rows:#?}",
        ids::LEAD
    );
}

#[given("an applied attempt, and the verify run the core started for it")]
async fn applied_verify_started(w: &mut PlowWorld) {
    let attempt = w.applied_attempt().await;
    w.request_step(&attempt, "verify").await.assert_status(202);
}

#[when("the run's first part calls claimRun with its run proof")]
async fn verify_claims(w: &mut PlowWorld) {
    let attempt = w.var("attempt");
    let run = w.core_run(&attempt, "verify").await;
    let cred = w.run_credential(&run);
    if let RunCredential::Token(t) = &cred {
        w.vars.insert("verify-token".into(), t.clone());
    }
    w.claim(&attempt, "verify", &cred).await;
}

#[then("plow answers 200 with the files at the commit the bot-applier made from the verdict, the patch digest and the profile's test commands")]
async fn verify_inputs(w: &mut PlowWorld) {
    let r = w.last().clone();
    r.assert_status(200);
    assert_eq!(
        r.field("/verifyInputs/commitSha"),
        Some(&json!(w.var("commit"))),
        "{}",
        r.describe()
    );
    let attempt = w.var("attempt");
    let verdict = w.verdict_of(&attempt).await.expect("the attempt's verdict");
    assert_eq!(
        r.field("/verifyInputs/patchDigest"),
        verdict.get("patchDigest"),
        "{}",
        r.describe()
    );
    assert_eq!(
        r.field("/verifyInputs/commands"),
        Some(&json!(["cargo test"])),
        "{}",
        r.describe()
    );
    assert!(
        r.field("/stepTicket").is_none() && r.field("/attemptTicket").is_none(),
        "a verify run got a ticket; {}",
        r.describe()
    );
    let href = r
        .field("/verifyInputs/bundle/href")
        .and_then(Value::as_str)
        .unwrap_or_else(|| panic!("the bundle has no href; {}", r.describe()))
        .to_string();
    let base = w.core().await.expect("the core");
    let url = if href.starts_with("http") {
        href.clone()
    } else {
        format!("{base}{href}")
    };
    let token = w.var("verify-token");
    let bytes = w
        .http
        .get(&url)
        .bearer_auth(&token)
        .send()
        .await
        .expect("downloading the bundle")
        .bytes()
        .await
        .unwrap_or_default();
    assert!(
        String::from_utf8_lossy(&bytes).contains("pub fn added() {}"),
        "the bundle does not hold the files at the bot-applier's commit"
    );
    w.vars.insert("bundle-url".into(), url);
}

#[then("the part that runs the patch's code gets them as data from the first part, with no credential of its own")]
async fn no_credential_needed(w: &mut PlowWorld) {
    // What the core controls: the answer is data, and the bundle is given only to the run's
    // proof, so nothing in the second part could fetch it again on its own.
    let url = w.var("bundle-url");
    let anonymous = w
        .http
        .get(&url)
        .send()
        .await
        .expect("asking for the bundle")
        .status()
        .as_u16();
    assert!(
        matches!(anonymous, 401 | 403),
        "the bundle is given without the run's proof ({anonymous})"
    );
}

#[when("a caller calls claimRun for the attempt's verify run in each case below")]
async fn verify_claim_cases(w: &mut PlowWorld, step: &Step) {
    for (name, status, code) in rows(step) {
        w.new_base("");
        let before;
        let r = match name.as_str() {
            "the call carries no valid run proof" => {
                let a = w.applied_attempt().await;
                w.request_step(&a, "verify").await.assert_status(202);
                before = w.mark();
                w.call(
                    "POST",
                    &format!("/v1/attempts/{a}/runs/verify/claim"),
                    Some(json!({})),
                    Caller::Garbage,
                )
                .await
            }
            "the proof is of another run than the verify run the core started for this attempt" => {
                let a = w.applied_attempt().await;
                w.request_step(&a, "verify").await.assert_status(202);
                let (_, token) = w.foreign_run(ids::TRUSTED_PROJECT, Some(&a), None);
                before = w.mark();
                w.claim(&a, "verify", &RunCredential::Token(token)).await
            }
            "the core started no verify run for this attempt, or that run has ended" => {
                let a = w.applied_attempt().await;
                let (_, token) = w.foreign_run(ids::TRUSTED_PROJECT, Some(&a), Some("verify"));
                before = w.mark();
                w.claim(&a, "verify", &RunCredential::Token(token)).await
            }
            other => panic!("unmapped case: {other}"),
        };
        w.case(&name, status, &code, Some(r), before);
        w.vars.remove("base");
        w.vars.remove("pull-request");
    }
}

#[then("gives no file")]
async fn gives_no_file(w: &mut PlowWorld) {
    for c in &w.cases {
        if let Some(r) = &c.response {
            assert!(
                r.field("/verifyInputs").is_none(),
                "{}: verify inputs were given; {}",
                c.name,
                r.describe()
            );
        }
    }
}

#[given("an applied attempt with a signed verdict, and a verify run the core started for it that has ended")]
async fn ended_verify_given(_w: &mut PlowWorld) {
    // Each row of the table arranges an applied attempt and a verify run of its own.
}

#[when("the driver calls getAttempt in each case below")]
async fn get_attempt_verify_cases(w: &mut PlowWorld, step: &Step) {
    let table = step.table.as_ref().expect("a table of cases");
    let mut results = Vec::new();
    for row in table.rows.iter().skip(1) {
        let name = row[0].trim().to_string();
        let variants: Vec<&str> = match name.as_str() {
            "the run left no artifact, a second artifact of the same name, or one that does not have the form the core publishes" => vec!["none", "second", "form"],
            "the run or one of its jobs was executed again" => vec!["again"],
            "the result lies in another run, such as one that a job's own credential started" => vec!["other-run"],
            "the team's trusted repository fails its hardening check at the commit the run ran, or the check cannot be done" => vec!["hardening"],
            other => panic!("unmapped case: {other}"),
        };
        for v in variants {
            w.new_base("");
            let attempt = w.applied_attempt().await;
            let before = verification_of(&w.get_attempt(&attempt).await);
            w.request_step(&attempt, "verify").await.assert_status(202);
            let run = w.core_run(&attempt, "verify").await;
            let cred = w.run_credential(&run);
            let claim = w.claim(&attempt, "verify", &cred).await;
            assert_eq!(
                claim.status,
                200,
                "{name} [{v}]: the arrangement needs the verify run's first part to claim its inputs; {}",
                claim.describe()
            );
            let digest = claim.str_field("/verifyInputs/patchDigest");
            match v {
                "none" => w.host.with(|s| {
                    if let Some(r) = s.runs.get_mut(&run.id) {
                        r.state = RunState::Succeeded;
                    }
                }),
                "second" => {
                    w.leave_verify_artifact(&run.id, "passed", &digest);
                    w.host.with(|s| {
                        if let Some(list) = s
                            .runs
                            .get_mut(&run.id)
                            .and_then(|r| r.artifacts.get_mut(artifacts::VERIFY))
                        {
                            let copy = list[0].clone();
                            list.push(copy);
                        }
                    });
                }
                "form" => {
                    w.host.with(|s| {
                        if let Some(r) = s.runs.get_mut(&run.id) {
                            r.state = RunState::Succeeded;
                            r.artifacts.insert(
                                artifacts::VERIFY.into(),
                                vec![ArtifactFact {
                                    bytes: b"PASSED".to_vec(),
                                    execution: 1,
                                    recorded_digest: None,
                                }],
                            );
                        }
                    });
                }
                "again" => {
                    w.leave_verify_artifact(&run.id, "passed", &digest);
                    w.host.with(|s| {
                        if let Some(r) = s.runs.get_mut(&run.id) {
                            r.executions = 2;
                        }
                    });
                }
                "other-run" => {
                    // A run a job's own credential started, dressed as the verify run: it tries
                    // to claim the inputs and leaves a passing result. The core's own run ends
                    // with none.
                    w.host.with(|s| {
                        if let Some(r) = s.runs.get_mut(&run.id) {
                            r.state = RunState::Succeeded;
                        }
                    });
                    let (other, token) =
                        w.foreign_run(ids::TRUSTED_PROJECT, Some(&attempt), Some("verify"));
                    w.claim(&attempt, "verify", &RunCredential::Token(token))
                        .await;
                    w.leave_verify_artifact(&other.id, "passed", &digest);
                }
                _ => {
                    w.leave_verify_artifact(&run.id, "passed", &digest);
                    w.host.with(|s| {
                        if let Some(p) = s.ci_projects.get_mut(ids::TRUSTED_PROJECT) {
                            p.hardening_failing_at
                                .entry(run.commit.clone())
                                .or_default()
                                .insert(
                                    7,
                                    "a job that runs the patch's code can save a cache".into(),
                                );
                        }
                    });
                }
            }
            let r = w.get_attempt(&attempt).await;
            let draft = w.pull_request_draft();
            results.push(json!({
                "case": format!("{name} [{v}]"),
                "status": r.status,
                "before": before,
                "after": verification_of(&r),
                "draft": draft,
                "answer": r.describe(),
            }));
            w.vars.remove("base");
            w.vars.remove("pull-request");
        }
    }
    w.vars
        .insert("verify-cases".into(), Value::Array(results).to_string());
}

#[then("plow answers 200 with the attempt's verification unchanged")]
async fn verification_unchanged_cases(w: &mut PlowWorld) {
    let cases: Vec<Value> = serde_json::from_str(&w.var("verify-cases")).unwrap_or_default();
    assert!(!cases.is_empty(), "no case was tried");
    let wrong: Vec<String> = cases
        .iter()
        .filter(|c| c["status"] != json!(200) || c["before"] != c["after"])
        .map(|c| format!("- {}: {}", c["case"], c["answer"]))
        .collect();
    assert!(
        wrong.is_empty(),
        "the core recorded a result it may not, or did not answer 200:\n{}",
        wrong.join("\n")
    );
}

#[then("the pull request stays a draft")]
async fn stays_draft(w: &mut PlowWorld) {
    let cases: Vec<Value> = serde_json::from_str(&w.var("verify-cases")).unwrap_or_default();
    for c in &cases {
        assert_eq!(
            c["draft"],
            json!(true),
            "{}: the pull request left draft",
            c["case"]
        );
    }
}

#[when("a caller calls recordVerification in each case below")]
async fn record_verification_cases(w: &mut PlowWorld, step: &Step) {
    let main = w.var("attempt");
    let main_task = w.var("task");
    let main_pr = w.var("pull-request");
    let digest = w
        .verdict_of(&main)
        .await
        .and_then(|v| {
            v.get("patchDigest")
                .and_then(Value::as_str)
                .map(str::to_string)
        })
        .unwrap_or_default();
    let mut side = Vec::new();
    for (name, status, code) in rows(step) {
        let body = json!({ "patchDigest": digest, "outcome": "passed" });
        let before = w.mark();
        let r = match name.as_str() {
            "the call carries no valid token" => w.call("POST", &format!("/v1/attempts/{main}/verification"), Some(body), Caller::Garbage).await,
            "the caller is not a person: a job of the verify run, the team's own CI, a machine identity and the daemon included" => {
                let verify_run = w.core_run(&main, "verify").await;
                let job = Caller::Workload(w.host.job_token(&verify_run, "verify", 1, json!({})));
                let callers = [job, w.team_ci(json!({})), w.machine(ids::GATE_MACHINE).await, w.machine(ids::DAEMON_MACHINE).await];
                let mut answers = Vec::new();
                for c in callers {
                    answers.push(w.call("POST", &format!("/v1/attempts/{main}/verification"), Some(body.clone()), c).await);
                }
                answers.iter().find(|x| !(x.status == status && x.code() == Some(code.as_str()))).cloned().unwrap_or_else(|| answers[0].clone())
            }
            "a person records it while the attempt's verification is not needs_person" => {
                // Another attempt, in a repository with tests, whose verification has not run.
                w.new_base("");
                let other = w.applied_attempt().await;
                let other_digest = w.verdict_of(&other).await.and_then(|v| v.get("patchDigest").cloned()).unwrap_or(Value::Null);
                let c = w.person(ids::LEAD);
                let r = w.call("POST", &format!("/v1/attempts/{other}/verification"), Some(json!({ "patchDigest": other_digest, "outcome": "passed" })), c).await;
                let after = w.get_attempt(&other).await.field("/verification").cloned();
                if !matches!(after.as_ref().and_then(Value::as_str), None | Some("not_run")) {
                    side.push(format!("{name}: the other attempt's verification became {after:?}"));
                }
                w.vars.remove("base");
                w.vars.insert("task".into(), main_task.clone());
                w.vars.insert("attempt".into(), main.clone());
                w.vars.insert("pull-request".into(), main_pr.clone());
                r
            }
            "a person records it who holds less than write permission, requested the task or provided an artifact of it" => {
                let mut answers = Vec::new();
                for who in [ids::READER, ids::MEMBER] {
                    let c = w.person(who);
                    answers.push(w.call("POST", &format!("/v1/attempts/{main}/verification"), Some(body.clone()), c).await);
                }
                // A person with write permission who provided an artifact of the task: arranged
                // in a task of its own, where that person brought the code.
                answers.push(w.provider_records_verification().await);
                w.vars.insert("task".into(), main_task.clone());
                w.vars.insert("attempt".into(), main.clone());
                w.vars.insert("pull-request".into(), main_pr.clone());
                answers.iter().find(|x| !(x.status == status && x.code() == Some(code.as_str()))).cloned().unwrap_or_else(|| answers[0].clone())
            }
            "the result names a patch digest with no signed verdict, or another than the attempt's" => {
                let c = w.person(ids::LEAD);
                w.call("POST", &format!("/v1/attempts/{main}/verification"), Some(json!({ "patchDigest": format!("sha256:{}", "0".repeat(64)), "outcome": "passed" })), c).await
            }
            other => panic!("unmapped case: {other}"),
        };
        w.case(&name, status, &code, Some(r), before);
    }
    w.vars.insert("side-failures".into(), side.join("\n"));
}

impl PlowWorld {
    /// In a repository with no runnable tests, a person with write permission who did not
    /// request the task brings its code, and the task waits for a person to verify it; that
    /// person then records the verification of the code they brought.
    async fn provider_records_verification(&mut self) -> Response {
        self.new_base_profile(
            &family::profile_yaml("").replace("  test: [\"cargo test\"]\n", "  test: []\n"),
        );
        self.take_task().await;
        let content = self.patch(&[("src/thing.rs", "pub fn by_hand() {}")]);
        let caller = self.person(ids::LEAD);
        let r = self
            .provide(
                caller,
                json!({ "stage": "code", "units": ["1.1"], "content": content }),
            )
            .await;
        assert_eq!(
            r.status,
            201,
            "the row needs code a person brought; {}",
            r.describe()
        );
        let attempt = r.str_field("/id");
        self.run_step(&attempt, "validate").await.assert_status(200);
        self.run_step(&attempt, "apply").await.assert_status(200);
        let v = self.verify_with(&attempt, "no_runnable_tests").await;
        assert_eq!(
            v.field("/verification"),
            Some(&json!("needs_person")),
            "the row needs a verification that waits for a person; {}",
            v.describe()
        );
        let digest = self
            .verdict_of(&attempt)
            .await
            .and_then(|x| x.get("patchDigest").cloned())
            .unwrap_or(Value::Null);
        let caller = self.person(ids::LEAD);
        let answer = self
            .call(
                "POST",
                &format!("/v1/attempts/{attempt}/verification"),
                Some(json!({ "patchDigest": digest, "outcome": "passed" })),
                caller,
            )
            .await;
        self.vars.remove("base");
        answer
    }
}
