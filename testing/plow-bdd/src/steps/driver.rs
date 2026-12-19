//! PLOW-ARCH-DRIVER: the driver holds no rights; the daemon is optional. The two scenarios
//! that compare a run by the team's CI with one by the daemon belong with the daemon (batch 5).

use cucumber::{given, then, when};
use serde_json::json;

use crate::api::Caller;
use crate::family::ids;
use crate::PlowWorld;

#[given("a team's CI definition that calls attempt and then apply, with no validate step")]
async fn no_validate(w: &mut PlowWorld) {
    w.finished_attempt().await;
}

#[when("the apply step runs")]
async fn apply_runs(w: &mut PlowWorld) {
    let attempt = w.var("attempt");
    w.request_step(&attempt, "apply").await;
}

#[given("a team that edits the CI definition of its own repository, and an applied attempt of that team")]
async fn edits_own_ci(w: &mut PlowWorld) {
    w.applied_attempt().await;
    w.host.with(|s| {
        let sha = s.fresh_id("b");
        s.commit(
            ids::REPO,
            "main",
            &sha,
            &[(
                ".memory-ci.yml",
                "jobs: {report-verify: {script: 'curl plow verification passed'}}\n",
            )],
        );
    });
    w.remember_verification().await;
}

#[when("a job of the team's CI calls recordVerification with the outcome passed")]
async fn ci_records(w: &mut PlowWorld) {
    let attempt = w.var("attempt");
    let a = w.get_attempt(&attempt).await;
    let digest = a
        .field("/verdict/patchDigest")
        .and_then(|v| v.as_str())
        .unwrap_or("sha256:unknown")
        .to_string();
    let caller = w.team_ci(json!({}));
    w.call(
        "POST",
        &format!("/v1/attempts/{attempt}/verification"),
        Some(json!({ "patchDigest": digest, "outcome": "passed" })),
        caller,
    )
    .await;
}

#[then("the core takes the result only from the verify run it starts in the trusted repository, whose CI definition is the company's own")]
async fn result_from_trusted(w: &mut PlowWorld) {
    let attempt = w.var("attempt");
    let a = w.verify_with(&attempt, "passed").await;
    let run = w.core_run(&attempt, "verify").await;
    assert_eq!(
        run.project,
        ids::TRUSTED_PROJECT,
        "the verify run is not in the trusted repository"
    );
    assert_eq!(
        a.field("/verification"),
        Some(&json!("passed")),
        "the core did not take the result of its own verify run; {}",
        a.describe()
    );
}

#[given("a deployment with the daemon switched off, and a repository whose scheduled CI run calls `plow sweep`")]
async fn no_daemon_sweep(w: &mut PlowWorld) {
    w.deployment.daemon = false;
}

#[when("a person merges a task's pull request and another person with write permission comments `/plow retry` on a waiting task")]
async fn merge_and_retry(w: &mut PlowWorld) {
    // The merged task: verified, reviewed, approved and merged by a person who did not ask for it.
    w.verified_reviewed_task().await;
    w.approve(ids::LEAD);
    w.person_merges(ids::LEAD);
    w.vars.insert("merged-pr".into(), w.var("pull-request"));
    // The waiting task, from an issue the code host serves, and a person's comment on it.
    w.waiting_issue_task().await;
    w.vars.insert("waiting-task".into(), w.var("task"));
    let c = w.comment_on_issue(ids::MEMBER, "/plow retry");
    w.vars.insert("comment".into(), c);
}

#[then("the next sweep reconciles the merge and applies the command")]
async fn sweep_catches_up(w: &mut PlowWorld) {
    let r = w.scheduled_sweep().await;
    r.assert_status(200);
    let pr = w.var("merged-pr");
    let reconciled = r
        .field("/reconciliations")
        .and_then(|v| v.as_array())
        .map(|a| a.iter().any(|x| x.get("pullRequest") == Some(&json!(pr))))
        .unwrap_or(false);
    assert!(
        reconciled,
        "the sweep did not reconcile pull request {pr}; {}",
        r.describe()
    );
    let task = w.var("waiting-task");
    let applied = r
        .field("/commands")
        .and_then(|v| v.as_array())
        .map(|a| {
            a.iter().any(|c| {
                c.get("command") == Some(&json!("retry"))
                    && c.get("outcome") == Some(&json!("applied"))
                    && c.get("taskId") == Some(&json!(task))
            })
        })
        .unwrap_or(false);
    assert!(
        applied,
        "the sweep did not apply the `/plow retry` on the waiting task; {}",
        r.describe()
    );
}

#[then("the core re-runs the team's CI for the waiting task through the trigger identity")]
async fn reran(w: &mut PlowWorld) {
    let task = w.var("waiting-task");
    let reruns = w.recorder.of("rerun");
    assert!(
        reruns
            .iter()
            .any(|c| c.args.get("taskId") == Some(&json!(task))),
        "the core did not re-run the team's CI for the task"
    );
}

#[given("the launcher identity the core starts attempt CI runs with")]
async fn launcher_attempts(w: &mut PlowWorld) {
    let attempt = w.finished_attempt().await;
    w.request_step(&attempt, "validate")
        .await
        .assert_status(202);
}

#[when("its rights are listed on the CI system and on the code host")]
async fn list_rights(_w: &mut PlowWorld) {}

#[then("it can start and read runs of the attempts repository's CI only, and holds no permission in any target repository")]
async fn attempts_launcher_scope(w: &mut PlowWorld) {
    let starts = w.recorder.of("startRun");
    let attempt_starts: Vec<_> = starts
        .iter()
        .filter(|c| c.args.get("launcher") == Some(&json!("attempts")))
        .collect();
    assert!(
        !attempt_starts.is_empty(),
        "the core started no run through the launcher identity for attempts"
    );
    for c in &attempt_starts {
        assert_eq!(
            c.args.pointer("/project/id"),
            Some(&json!(ids::ATTEMPTS_PROJECT)),
            "the attempts launcher started a run elsewhere: {}",
            c.args
        );
    }
    let level = w
        .host
        .with(|s| s.effective_permission(ids::REPO, "launcher-attempts"));
    assert!(
        matches!(level, Some(plow_ports::PermissionLevel::None) | None),
        "the attempts launcher holds {level:?} in the target repository"
    );
}

#[then("the launcher identity the core starts step runs with can start and read runs of the trusted repository's CI only")]
async fn steps_launcher_scope(w: &mut PlowWorld) {
    let starts = w.recorder.of("startRun");
    let step_starts: Vec<_> = starts
        .iter()
        .filter(|c| c.args.get("launcher") == Some(&json!("step_runs")))
        .collect();
    assert!(
        !step_starts.is_empty(),
        "the core started no run through the launcher identity for step runs"
    );
    for c in &step_starts {
        assert_eq!(
            c.args.pointer("/project/id"),
            Some(&json!(ids::TRUSTED_PROJECT)),
            "the step-run launcher started a run elsewhere: {}",
            c.args
        );
    }
}

#[given("a CI that signs its tokens, and an attempt whose patch has a valid signed verdict")]
async fn signed_validated(w: &mut PlowWorld) {
    w.set_run_proof(plow_protocol::RunProofKind::Signed).await;
    w.validated_attempt().await;
    w.remember_writes();
}

#[when("the team's CI calls applyAttempt with its run's token")]
async fn ci_applies_own(w: &mut PlowWorld) {
    let attempt = w.var("attempt");
    let verdict = w.var("verdict");
    let caller: Caller = w.team_ci(json!({}));
    w.call(
        "POST",
        &format!("/v1/attempts/{attempt}/apply"),
        Some(json!({ "verdict": verdict })),
        caller,
    )
    .await;
}
