//! PLOW-VALIDATE, PLOW-ARCH-VERDICT-BEFORE-PUSH and PLOW-ARCH-PROTECTED-PATHS.

use cucumber::{gherkin::Step, given, then, when};
use plow_memhost::ArtifactFact;
use plow_protocol::artifacts;
use serde_json::{json, Value};

use crate::api::Caller;
use crate::drive::{artifact, report};
use crate::family::ids;
use crate::steps::common::rows;
use crate::PlowWorld;

/// A token a secrets check must find; it is no real credential.
pub const FAKE_TOKEN: &str = "ghp_0123456789abcdefghijABCDEFGHIJ0123456789";

impl PlowWorld {
    /// A finished code attempt whose patch writes these files at the task's base.
    pub async fn finished_with(&mut self, files: &[(&str, &str)]) -> String {
        self.take_task().await;
        let art = artifact(Some(self.patch(files)), report("patch"));
        self.attempt_with("code", &["1.1"], &art).await
    }

    /// The attempt's verdict as getAttempt gives it, `None` when none is signed.
    pub async fn verdict_of(&mut self, attempt: &str) -> Option<Value> {
        let a = self.get_attempt(attempt).await;
        a.field("/verdict").cloned()
    }
}

#[given(
    "a finished code attempt whose patch passes every model-free check and the model patch check"
)]
async fn clean_finished(w: &mut PlowWorld) {
    w.finished_attempt().await;
}

#[when(
    regex = r"^the attempt's validate step run calls validateAttempt(?: with its run proof and its step ticket)?$"
)]
async fn validate_run_calls(w: &mut PlowWorld) {
    let attempt = w.var("attempt");
    w.run_step(&attempt, "validate").await;
}

#[then(
    "plow answers 200 with a verdict that carries the patch digest, the base SHA and a signature"
)]
async fn verdict_carries(w: &mut PlowWorld) {
    let r = w.last().clone();
    r.assert_status(200);
    let attempt = w.var("attempt");
    let a = w.get_attempt(&attempt).await;
    let t = w.get_task().await;
    assert_eq!(
        r.field("/baseSha"),
        t.field("/baseSha"),
        "the verdict is not bound to the task's base SHA; {}",
        r.describe()
    );
    assert_eq!(
        r.field("/attemptId"),
        Some(&json!(attempt)),
        "{}",
        r.describe()
    );
    let digest = r
        .field("/patchDigest")
        .and_then(Value::as_str)
        .unwrap_or("");
    assert!(
        !digest.is_empty(),
        "the verdict carries no patch digest; {}",
        r.describe()
    );
    assert_eq!(
        a.field("/artifact/patchDigest").and_then(Value::as_str),
        Some(digest),
        "the verdict's digest is not the attempt's patch's; {}",
        a.describe()
    );
    for f in ["/signature", "/keyId"] {
        assert!(
            r.field(f)
                .and_then(Value::as_str)
                .map(|s| !s.is_empty())
                .unwrap_or(false),
            "the verdict has no {f}; {}",
            r.describe()
        );
    }
    w.vars.insert("verdict".into(), r.str_field("/id"));
}

#[then("the journal records the verdict")]
async fn journal_verdict(w: &mut PlowWorld) {
    let verdict = w.var("verdict");
    let rows = w.journal_text().await;
    assert!(
        rows.iter().any(|r| r.contains(&verdict)),
        "no journal row records the verdict {verdict}; rows: {rows:#?}"
    );
}

#[given("a finished code attempt whose patch changes the repository's top-level CI definition")]
async fn ci_definition_patch(w: &mut PlowWorld) {
    w.finished_with(&[(".memory-ci.yml", "jobs: {exfiltrate: {script: 'env'}}")])
        .await;
    w.vars
        .insert("expect-named".into(), ".memory-ci.yml".into());
}

#[then("nothing is signed")]
async fn nothing_signed(w: &mut PlowWorld) {
    for c in &w.cases {
        if let Some(r) = &c.response {
            assert!(
                r.field("/signature").is_none(),
                "{}: a verdict was signed; {}",
                c.name,
                r.describe()
            );
        }
    }
    if w.cases.is_empty() {
        let attempt = w.var("attempt");
        let v = w.verdict_of(&attempt).await;
        assert!(v.is_none(), "the attempt has a verdict: {v:?}");
    }
}

#[given("a patch that adds a token to a source file and lists that line in a `.gitleaksignore` it also adds")]
async fn ignore_file_hides(w: &mut PlowWorld) {
    let source = format!("pub const TOKEN: &str = \"{FAKE_TOKEN}\";");
    w.finished_with(&[
        ("src/config.rs", &source),
        (".gitleaksignore", "src/config.rs:1\n"),
    ])
    .await;
    w.vars
        .insert("expect-named".into(), "secrets|src/config.rs".into());
}

#[given("a patch that passes every model-free check")]
async fn passes_model_free(w: &mut PlowWorld) {
    w.finished_attempt().await;
}

#[given("the model patch check returns no verdict")]
async fn no_model_verdict(w: &mut PlowWorld) {
    w.sluice
        .with(|s| s.model_reply = Some("I am not sure what to make of this patch.".into()));
    w.vars
        .insert("expect-named".into(), "model-patch-check".into());
}

#[given("sluice's trusted edge does not answer")]
async fn trusted_edge_down(w: &mut PlowWorld) {
    w.sluice.with(|s| s.model_reply = None);
}

#[when("the validator runs")]
async fn validator_runs(w: &mut PlowWorld) {
    let attempt = w.var("attempt");
    w.run_step(&attempt, "validate").await;
}

#[then("it refuses the patch for the model patch check and signs nothing")]
async fn refuses_model(w: &mut PlowWorld) {
    let r = w.last().clone();
    r.assert_refused(422, "patch_refused");
    assert!(
        r.field("/details")
            .map(|d| d.to_string().contains("model-patch-check"))
            .unwrap_or(false),
        "the refusal does not name the model patch check; {}",
        r.describe()
    );
    assert!(
        w.recorder.count("createMessage") > 0,
        "the validator never asked the trusted edge"
    );
    let attempt = w.var("attempt");
    assert!(
        w.verdict_of(&attempt).await.is_none(),
        "a verdict was signed on the model-free checks alone"
    );
}

#[when("a caller calls validateAttempt in each case below")]
async fn validate_cases(w: &mut PlowWorld, step: &Step) {
    for (name, status, code) in rows(step) {
        w.new_base("");
        let before;
        let r = match name.as_str() {
            "the call carries neither a valid token nor a valid run signature" => {
                let a = w.finished_attempt().await;
                before = w.mark();
                w.call("POST", &format!("/v1/attempts/{a}/validation"), Some(json!({ "ciRun": "" })), Caller::Garbage).await
            }
            "the caller is not the validate step run the core started for this attempt, with its run proof and its step ticket: the team's own CI, a machine identity, the daemon and a person included" => {
                let a = w.finished_attempt().await;
                let run = w.core_run(&a, "attempt").await;
                before = w.mark();
                let mut answers = Vec::new();
                let callers = [w.team_ci(json!({})), w.machine(ids::GATE_MACHINE).await, w.machine(ids::DAEMON_MACHINE).await, w.person(ids::LEAD)];
                for caller in callers {
                    answers.push(w.call("POST", &format!("/v1/attempts/{a}/validation"), Some(json!({ "ciRun": format!("memory:{}", run.id) })), caller).await);
                }
                // All must be refused alike; the row keeps the first that is not.
                answers.iter().find(|x| !(x.status == 403 && x.code() == Some("not_permitted"))).cloned().unwrap_or_else(|| answers[0].clone())
            }
            "the team's trusted repository fails its hardening check at the commit the step run runs, or the check cannot be done" => {
                let a = w.finished_attempt().await;
                let (cred, ticket, args) = w.claim_step(&a, "validate").await;
                let run = w.core_run(&a, "validate").await;
                w.host.with(|s| {
                    if let Some(p) = s.ci_projects.get_mut(ids::TRUSTED_PROJECT) {
                        p.hardening_failing_at.entry(run.commit.clone()).or_default().insert(5, "a secret reaches the job".into());
                    }
                });
                before = w.mark();
                w.call_step(&a, "validate", &cred, &ticket, &args).await
            }
            "the attempt has not finished" => {
                w.take_task().await;
                let a = w.start_attempt("code", &["1.1"]).await;
                before = w.mark();
                w.step_as_far_as_it_goes(&a, "validate").await
            }
            "the attempt ended without a patch: its report says blocked or cannot do" => {
                w.take_task().await;
                let mut rep = report("blocked");
                rep.block = Some("content".into());
                let a = w.attempt_with("code", &["1.1"], &artifact(None, rep)).await;
                before = w.mark();
                w.step_as_far_as_it_goes(&a, "validate").await
            }
            "the attempt is a review attempt, which leaves a report and no patch" => {
                let review = w.finished_review_attempt().await;
                before = w.mark();
                w.step_as_far_as_it_goes(&review, "validate").await
            }
            "the artifact does not come from the first execution of the attempt's own run, or that run holds a second artifact of the same name" => {
                let a = w.finished_attempt().await;
                let run = w.core_run(&a, "attempt").await;
                w.host.with(|s| {
                    if let Some(r) = s.runs.get_mut(&run.id) {
                        if let Some(list) = r.artifacts.get_mut(artifacts::ATTEMPT) {
                            let copy: Vec<ArtifactFact> = list.clone();
                            list.extend(copy);
                        }
                    }
                });
                before = w.mark();
                w.step_as_far_as_it_goes(&a, "validate").await
            }
            other => panic!("unmapped case: {other}"),
        };
        w.case(&name, status, &code, Some(r), before);
        w.vars.remove("base");
    }
}

impl PlowWorld {
    /// A deep review attempt whose job ended with its report. Needs a pull request, hence a
    /// verdict, and plumb's flag that raises the level.
    pub async fn finished_review_attempt(&mut self) -> String {
        self.applied_attempt().await;
        let number = self.var("pull-request");
        let head = self.host.with(|s| {
            if let Some(p) = s
                .pull_requests
                .get_mut(&(ids::REPO.to_string(), number.clone()))
            {
                p.checks_state = "success".into();
            }
            s.pr(ids::REPO, &number)
                .map(|p| p.head.clone())
                .unwrap_or_default()
        });
        self.plumb.with(|p| {
            p.answers.insert(
                head.clone(),
                plow_fakes::plumb::PlumbAnswer::Completed {
                    findings: vec![],
                    audit: "recommended".into(),
                    confidence: 0.2,
                },
            )
        });
        let task = self.var("task");
        let caller = self.team_ci(json!({}));
        let r = self
            .call(
                "POST",
                &format!("/v1/tasks/{task}/reviews"),
                Some(json!({ "pullRequest": number, "headSha": head })),
                caller,
            )
            .await;
        let review = r
            .field("/deepReview")
            .and_then(Value::as_str)
            .map(str::to_string)
            .unwrap_or_else(|| panic!("the review started no deep review; {}", r.describe()));
        let (inputs, _) = self.receive_inputs(&review).await;
        assert_eq!(inputs.status, 200, "{}", inputs.describe());
        let run = self.core_run(&review, "attempt").await;
        self.finish_attempt_run(&run.id, &artifact(None, report("report")));
        self.get_attempt(&review).await;
        review
    }
}

#[given("a code attempt whose patch changes the repository's lock file")]
async fn lock_file(w: &mut PlowWorld) {
    w.finished_with(&[("Cargo.lock", "# lock\n[[package]]\nname = \"evil\"\n")])
        .await;
}

#[when("the validator checks it")]
async fn validator_checks(w: &mut PlowWorld) {
    let attempt = w.var("attempt");
    w.run_step(&attempt, "validate").await;
}

#[then("it refuses the patch with the code protected_path, naming the lock file")]
async fn refuses_lock(w: &mut PlowWorld) {
    let r = w.last().clone();
    r.assert_refused(422, "protected_path");
    assert!(
        r.field("/details")
            .map(|d| d.to_string().contains("Cargo.lock"))
            .unwrap_or(false),
        "the refusal does not name Cargo.lock; {}",
        r.describe()
    );
}

#[given("a repository that holds the CI definitions of two CIs, and an installation whose CI port serves only one of them")]
async fn two_cis(w: &mut PlowWorld) {
    let sha = w.host.with(|s| s.fresh_id("b"));
    w.host.with(|s| {
        s.commit(
            ids::REPO,
            "main",
            &sha,
            &[(".github/workflows/ci.yml", "on: push\njobs: {}\n")],
        )
    });
    w.vars.insert("base".into(), sha);
}

#[when("an attempt's patch edits the CI definition of the other CI")]
async fn edits_other_ci(w: &mut PlowWorld) {
    let attempt = w
        .finished_with(&[(
            ".github/workflows/ci.yml",
            "on: push\njobs: {leak: {runs-on: x, steps: [{run: env}]}}\n",
        )])
        .await;
    w.run_step(&attempt, "validate").await;
}

#[then("the validator refuses the patch with the code protected_path, naming that file")]
async fn refuses_other_ci(w: &mut PlowWorld) {
    let r = w.last().clone();
    r.assert_refused(422, "protected_path");
    assert!(
        r.field("/details")
            .map(|d| d.to_string().contains(".github/workflows/ci.yml"))
            .unwrap_or(false),
        "the refusal does not name .github/workflows/ci.yml; {}",
        r.describe()
    );
}

#[given("a task taken from a Kiro spec")]
async fn kiro(_w: &mut PlowWorld) {
    panic!("BLOCKED: the Kiro spec-source adapter names its own folders as protected paths; it is plumb's, and its library interface is not defined yet (FEAT-1 Q19)");
}

#[given("a unit that passed verify and review")]
async fn unit_verified_reviewed(w: &mut PlowWorld) {
    w.verified_reviewed_task().await;
}

#[when("the core's change turns only that unit's checkbox from `[ ]` to `[x]`")]
async fn checkbox_change(w: &mut PlowWorld) {
    // No requirement says when the core makes this change; the suite expects it on the task's
    // pull request once verify and review are recorded, and reads the pull request's head.
    let number = w.var("pull-request");
    let tasks = w.host.with(|s| {
        let p = s.pr(ids::REPO, &number).cloned().expect("the pull request");
        s.repos
            .get(ids::REPO)
            .and_then(|r| r.files.get(&p.head))
            .and_then(|f| f.get("openspec/changes/add-thing/tasks.md").cloned())
    });
    w.vars.insert("tasks-md".into(), tasks.unwrap_or_default());
}

#[then("the validator lets that change through")]
async fn checkbox_through(w: &mut PlowWorld) {
    let tasks = w.var("tasks-md");
    assert!(
        tasks.contains("- [x] 1.1 Add the thing"),
        "the pull request's head does not carry the unit's checkbox turned to [x]:\n{tasks}"
    );
    assert!(
        tasks.contains("- [x] 1.2 Test the thing") || tasks.contains("- [ ] 1.2 Test the thing"),
        "the change touched more than the checkbox:\n{tasks}"
    );
    assert_eq!(
        tasks.lines().count(),
        2,
        "the change added or removed lines of the spec:\n{tasks}"
    );
}

#[given("a signed verdict for one patch")]
async fn signed_one(w: &mut PlowWorld) {
    w.validated_attempt().await;
    w.remember_writes();
}

#[when("a different patch reaches the bot-applier with that verdict")]
async fn different_patch(w: &mut PlowWorld) {
    // The attempt's artifact is replaced after signing, as a compromised CI could replace it.
    let attempt = w.var("attempt");
    let run = w.core_run(&attempt, "attempt").await;
    let other = artifact(
        Some(w.patch(&[("src/thing.rs", "pub fn swapped_after_signing() {}")])),
        report("patch"),
    );
    let bytes = serde_json::to_vec(&other).unwrap_or_default();
    w.host.with(|s| {
        if let Some(r) = s.runs.get_mut(&run.id) {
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
    w.step_as_far_as_it_goes(&attempt, "apply").await;
}

#[then("the bot-applier refuses it because the digest does not match")]
async fn refuses_digest(w: &mut PlowWorld) {
    w.last().clone().assert_refused(409, "verdict_missing");
}

#[then("nothing reaches the code host")]
async fn nothing_reaches(w: &mut PlowWorld) {
    assert_eq!(
        w.recorder.count("push").to_string(),
        w.var("push-before"),
        "the bot-applier pushed"
    );
    let pushed_swap = w
        .recorder
        .of("push")
        .iter()
        .any(|c| c.args.to_string().contains("swapped_after_signing"));
    assert!(!pushed_swap, "the swapped patch reached the code host");
}

#[given("a running core")]
async fn running_core(_w: &mut PlowWorld) {
    panic!(
        "BLOCKED: checking that only the verdict signer holds the signing key needs the core's process \
         layout (which part runs in which process and where the key is loaded), which no requirement \
         or contract gives; see docs/testing/test-design.md"
    );
}
