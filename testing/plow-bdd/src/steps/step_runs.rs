//! PLOW-STEP-RUNS: the core itself starts every run that signs, pushes, verifies or merges.

use cucumber::{gherkin::Step, given, then, when};
use plow_protocol::{Capability, RunProofKind};
use serde_json::json;

use crate::api::{Caller, RunCredential};
use crate::family::{self, ids};
use crate::steps::common::rows;
use crate::PlowWorld;

#[given("a deployment with the daemon switched off, a CI whose run proof is not `none`, and a finished code attempt whose patch passes every model-free check and the model patch check")]
async fn finished_clean(w: &mut PlowWorld) {
    w.deployment.daemon = false;
    w.set_run_proof(RunProofKind::Signed).await;
    w.finished_attempt().await;
}

#[when("the team's CI calls requestStepRun for the step `validate` and that attempt")]
async fn ci_requests_validate(w: &mut PlowWorld) {
    let attempt = w.var("attempt");
    w.vars
        .insert("runs-before".into(), w.core_runs_started().to_string());
    w.request_step(&attempt, "validate").await;
}

#[then("plow answers 202 with the reference of a step run the core started in the team's trusted repository, through the launcher identity for step runs")]
async fn started_in_trusted(w: &mut PlowWorld) {
    let r = w.last().clone();
    r.assert_status(202);
    let attempt = w.var("attempt");
    let run = w.core_run(&attempt, "validate").await;
    assert_eq!(
        r.str_field("/ciRun"),
        format!("memory:{}", run.id),
        "{}",
        r.describe()
    );
    assert_eq!(
        run.project,
        ids::TRUSTED_PROJECT,
        "the step run is not in the trusted repository"
    );
    let start = w.recorder.of("startRun").into_iter().find(|c| {
        c.args.get("attempt_id") == Some(&json!(attempt))
            && c.args.get("run") == Some(&json!("validate"))
    });
    let start = start.expect("the core's startRun for the validate run");
    assert_eq!(
        start.args.get("launcher"),
        Some(&json!("step_runs")),
        "the run was not started through the launcher identity for step runs: {}",
        start.args
    );
}

#[then("that run claims its step ticket with its proof and calls validateAttempt with both, which plow answers with a signed verdict")]
async fn run_validates(w: &mut PlowWorld) {
    let attempt = w.var("attempt");
    let run = w.core_run(&attempt, "validate").await;
    let cred = w.run_credential(&run);
    let claim = w.claim(&attempt, "validate", &cred).await;
    claim.assert_status(200);
    let ticket = claim.str_field("/stepTicket/ticket");
    let ci_run = claim
        .field("/stepTicket/arguments/ciRun")
        .cloned()
        .unwrap_or_default();
    let v = w
        .call(
            "POST",
            &format!("/v1/attempts/{attempt}/validation"),
            Some(json!({ "ciRun": ci_run })),
            Caller::Run {
                proof: cred,
                step_ticket: Some(ticket),
            },
        )
        .await;
    v.assert_status(200);
    for f in ["/signature", "/patchDigest", "/baseSha", "/keyId"] {
        assert!(
            v.field(f).is_some(),
            "the verdict lacks {f}; {}",
            v.describe()
        );
    }
}

impl PlowWorld {
    /// A code attempt whose patch has a valid signed verdict. Needs plumb's model-free checks.
    pub async fn validated_attempt(&mut self) -> String {
        let attempt = self.finished_attempt().await;
        let v = self.run_step(&attempt, "validate").await;
        assert_eq!(
            v.status,
            200,
            "the arrangement needs a signed verdict; {}",
            v.describe()
        );
        self.vars.insert("verdict".into(), v.str_field("/id"));
        attempt
    }
}

#[given("an attempt whose patch has a valid signed verdict")]
async fn validated(w: &mut PlowWorld) {
    w.validated_attempt().await;
    w.remember_writes();
}

#[when("a job of the team's CI calls applyAttempt with its own token")]
async fn ci_applies(w: &mut PlowWorld) {
    let attempt = w.var("attempt");
    let verdict = w.var("verdict");
    let caller = w.team_ci(json!({}));
    w.call(
        "POST",
        &format!("/v1/attempts/{attempt}/apply"),
        Some(json!({ "verdict": verdict })),
        caller,
    )
    .await;
}

#[given("a verify run whose job that runs the patch's code starts another run of the trusted repository with the credential the CI put into it")]
async fn verify_and_job_run(w: &mut PlowWorld) {
    let attempt = w.applied_attempt().await;
    w.request_step(&attempt, "verify").await.assert_status(202);
    w.remember_verification().await;
    let (other, token) = w.foreign_run(ids::TRUSTED_PROJECT, Some(&attempt), Some("verify"));
    w.host.with(|s| {
        if let Some(r) = s.runs.get_mut(&other.id) {
            // The CI's record: a job's own credential started it, not the core's launcher.
            r.core_run = None;
        }
    });
    w.vars.insert("other-token".into(), token);
}

#[when("that other run calls claimRun for the attempt's verify run")]
async fn other_run_claims(w: &mut PlowWorld) {
    let attempt = w.var("attempt");
    let token = w.var("other-token");
    w.claim(&attempt, "verify", &RunCredential::Token(token))
        .await;
}

#[given("an attempt whose patch has a valid signed verdict, and a step ticket the core issued to a step run for validateAttempt and that attempt")]
async fn validated_with_ticket(w: &mut PlowWorld) {
    w.validated_attempt().await;
    w.remember_writes();
}

#[when("that step run calls applyAttempt with its proof and that step ticket")]
async fn validate_run_applies(w: &mut PlowWorld) {
    let attempt = w.var("attempt");
    let run_id = w.var("validate-run");
    let run = w
        .host
        .with(|s| s.runs.get(&run_id).cloned())
        .expect("the validate run");
    let token = w
        .host
        .job_token(&run, plow_memhost::CLAIM_JOB, 1, json!({}));
    let ticket = w.var("validate-ticket");
    let verdict = w.var("verdict");
    w.call(
        "POST",
        &format!("/v1/attempts/{attempt}/apply"),
        Some(json!({ "verdict": verdict })),
        Caller::Run {
            proof: RunCredential::Token(token),
            step_ticket: Some(ticket),
        },
    )
    .await;
}

#[given("a finished attempt, and a validate run the core started for it that claimed its step ticket and ended, as the CI port's `readRun` shows, with no verdict and no refusal recorded")]
async fn ended_validate_run(w: &mut PlowWorld) {
    let attempt = w.finished_attempt().await;
    w.request_step(&attempt, "validate")
        .await
        .assert_status(202);
    let run = w.core_run(&attempt, "validate").await;
    let cred = w.run_credential(&run);
    let claim = w.claim(&attempt, "validate", &cred).await;
    claim.assert_status(200);
    w.vars.insert("old-run".into(), run.id.clone());
    w.vars
        .insert("old-ticket".into(), claim.str_field("/stepTicket/ticket"));
    w.host.with(|s| {
        if let Some(r) = s.runs.get_mut(&run.id) {
            r.state = plow_ports::ci::RunState::Succeeded;
        }
    });
}

#[then("plow answers 202 with the reference of a new step run")]
async fn new_step_run(w: &mut PlowWorld) {
    let r = w.last().clone();
    r.assert_status(202);
    let before: usize = w.var("runs-before").parse().unwrap_or(0);
    assert_eq!(
        w.core_runs_started(),
        before + 1,
        "the core did not start exactly one new run"
    );
    let attempt = w.var("attempt");
    let newest = w.core_run(&attempt, "validate").await;
    assert_ne!(
        newest.id,
        w.var("old-run"),
        "the newest validate run is the ended one"
    );
    assert_eq!(
        r.str_field("/ciRun"),
        format!("memory:{}", newest.id),
        "the answer does not name the new run"
    );
}

#[then("the step ticket of the ended run is void")]
async fn old_ticket_void(w: &mut PlowWorld) {
    let attempt = w.var("attempt");
    let run_id = w.var("old-run");
    let run = w
        .host
        .with(|s| s.runs.get(&run_id).cloned())
        .expect("the ended run");
    let token = w
        .host
        .job_token(&run, plow_memhost::CLAIM_JOB, 1, json!({}));
    let r = w
        .call(
            "POST",
            &format!("/v1/attempts/{attempt}/validation"),
            Some(json!({ "ciRun": "" })),
            Caller::Run {
                proof: RunCredential::Token(token),
                step_ticket: Some(w.var("old-ticket")),
            },
        )
        .await;
    assert!(
        r.code() == Some("not_permitted") || r.code() == Some("identity_invalid"),
        "the ended run's ticket still opens validateAttempt; {}",
        r.describe()
    );
}

#[given("a step run the core started for applyAttempt and a validated attempt, and the step ticket the core handed that run")]
async fn apply_run_ticket(w: &mut PlowWorld) {
    let attempt = w.validated_attempt().await;
    w.request_step(&attempt, "apply").await.assert_status(202);
    let run = w.core_run(&attempt, "apply").await;
    let cred = w.run_credential(&run);
    let claim = w.claim(&attempt, "apply", &cred).await;
    claim.assert_status(200);
    w.vars
        .insert("apply-ticket".into(), claim.str_field("/stepTicket/ticket"));
    w.remember_writes();
}

#[when("a job of another CI run calls applyAttempt with that step ticket beside its own proof")]
async fn other_run_applies(w: &mut PlowWorld) {
    let attempt = w.var("attempt");
    let (_, token) = w.foreign_run(ids::TRUSTED_PROJECT, Some(&attempt), Some("apply"));
    let verdict = w.var("verdict");
    w.call(
        "POST",
        &format!("/v1/attempts/{attempt}/apply"),
        Some(json!({ "verdict": verdict })),
        Caller::Run {
            proof: RunCredential::Token(token),
            step_ticket: Some(w.var("apply-ticket")),
        },
    )
    .await;
}

#[when("a caller calls requestStepRun in each case below")]
async fn request_step_cases(w: &mut PlowWorld, step: &Step) {
    let merge_on = family::profile_yaml("").replace("merge: off", "merge: on");
    for (name, status, code) in rows(step) {
        w.new_base("");
        // The adapters as the standard arrangement publishes them; a row that needs another
        // manifest changes it below, and the core restarts to read it.
        let standard = plow_memhost::manifest(
            &[
                Capability::RunProof,
                Capability::RunReference,
                Capability::RunArtifact,
                Capability::DeliveryAuth,
            ],
            Some(RunProofKind::Signed),
        );
        if w.host.with(|s| s.manifest_ci != standard) {
            w.change_host(|s| s.manifest_ci = standard.clone()).await;
        }
        w.host.with(|s| {
            if let Some(p) = s.ci_projects.get_mut(ids::TRUSTED_PROJECT) {
                p.hardening_failing.clear();
            }
        });
        let (attempt, step_name, caller): (String, &str, Caller) = match name.as_str() {
            "the call carries no valid token" => (w.finished_attempt().await, "validate", Caller::Garbage),
            "the caller is a machine identity the config does not allow for the repository" => {
                let a = w.finished_attempt().await;
                (a, "validate", w.machine(ids::GATE_MACHINE).await)
            }
            "the caller presents a person's token" => (w.finished_attempt().await, "validate", w.person(ids::MEMBER)),
            "no attempt has that id" => ("no-such-attempt".into(), "validate", w.team_ci(json!({}))),
            "the step is `merge` and the team did not turn plow merge on" => {
                // Every other merge condition holds, so only plow merge being off refuses.
                w.verified_reviewed_task().await;
                w.approve(ids::LEAD);
                (w.var("attempt"), "merge", w.team_ci(json!({})))
            }
            "the step is `validate` and the attempt has not finished" => {
                w.take_task().await;
                (w.start_attempt("code", &["1.1"]).await, "validate", w.team_ci(json!({})))
            }
            "the step is `apply` and the attempt's patch has no signed verdict" => (w.finished_attempt().await, "apply", w.team_ci(json!({}))),
            "the step is `verify` and the attempt is not applied" => (w.finished_attempt().await, "verify", w.team_ci(json!({}))),
            "the step is `verify`, and the attempt's last two verify runs ended without a result with no `/plow retry` of a person since, or a person has brought a corrected version of all its units" => {
                let a = w.applied_attempt().await;
                for _ in 0..2 {
                    w.request_step(&a, "verify").await.assert_status(202);
                    let run = w.core_run(&a, "verify").await;
                    w.fail_run(&run.id, None);
                    w.get_attempt(&a).await;
                }
                (a, "verify", w.team_ci(json!({})))
            }
            "the team's trusted repository fails its hardening check, or the check cannot be done" => {
                let a = w.finished_attempt().await;
                w.host.with(|s| {
                    if let Some(p) = s.ci_projects.get_mut(ids::TRUSTED_PROJECT) {
                        p.hardening_failing.insert(3, "a job can run outside the pool".into());
                    }
                });
                (a, "validate", w.team_ci(json!({})))
            }
            "the step is `merge`, the team turned plow merge on, and a run of the attempt that counts for plow merge was not proved as `signed` (PLOW-MERGE)" => {
                // The attempt's runs prove themselves at `read_back`; then the CI is `signed`
                // again, and every other merge condition holds.
                w.set_run_proof(RunProofKind::ReadBack).await;
                w.new_base_profile(&merge_on);
                w.verified_reviewed_task().await;
                w.approve(ids::LEAD);
                w.set_run_proof(RunProofKind::Signed).await;
                (w.var("attempt"), "merge", w.team_ci(json!({})))
            }
            "the repository's CI has the run proof `none`" => {
                let a = w.finished_attempt().await;
                w.change_host(|s| s.manifest_ci.run_proof = None).await;
                (a, "validate", w.team_ci(json!({})))
            }
            "the CI adapter cannot give the reference of a run it starts" => {
                let a = w.finished_attempt().await;
                w.change_host(|s| s.manifest_ci.capabilities.retain(|c| c.capability != Capability::RunReference)).await;
                (a, "validate", w.team_ci(json!({})))
            }
            "the step is `verify` and the CI adapter lacks `run_artifact`" => {
                let a = w.applied_attempt().await;
                w.change_host(|s| s.manifest_ci.capabilities.retain(|c| c.capability != Capability::RunArtifact)).await;
                (a, "verify", w.team_ci(json!({})))
            }
            other => panic!("unmapped case: {other}"),
        };
        let before = w.mark();
        let r = w
            .call(
                "POST",
                &format!("/v1/attempts/{attempt}/step-runs"),
                Some(json!({ "step": step_name })),
                caller,
            )
            .await;
        w.case(&name, status, &code, Some(r), before);
        w.vars.remove("base");
        w.vars.remove("pull-request");
    }
}

#[then("no step run is started")]
async fn no_step_run(w: &mut PlowWorld) {
    for c in &w.cases {
        assert_eq!(c.runs_started, 0, "{}: the core started a run", c.name);
    }
}
