//! PLOW-PORTS, PLOW-PORT-CODE-HOST, PLOW-PORT-CI and PLOW-PORT-TRACKER.

use cucumber::{given, then, when};
use plow_ports::code_host::PullRequestState;
use plow_ports::{ActorKind, PermissionLevel};
use serde_json::{json, Value};

use crate::family::{self, ids};
use crate::PlowWorld;

#[given("a task that waits for a person, and a `/plow retry` comment by an actor whose permission in the repository the code host adapter cannot read")]
async fn retry_unreadable_permission(w: &mut PlowWorld) {
    w.waiting_issue_task().await;
    w.host.with(|s| {
        s.actor("u-hidden", Some(ActorKind::Person));
        s.grant(ids::REPO, "u-hidden", None);
    });
    let c = w.comment_on_issue("u-hidden", "/plow retry");
    w.vars.insert("comment".into(), c);
}

#[when(regex = r"^the driver calls postCommand for (?:that|the) comment$")]
async fn post_that_comment(w: &mut PlowWorld) {
    let c = w.var("comment");
    w.post_comment_command(&c).await;
}

#[given("a repository whose code host does not answer")]
async fn code_host_down(w: &mut PlowWorld) {
    w.core().await.expect("the core runs");
    w.host.with(|s| s.outage.code_host = true);
}

#[when("the driver calls intakeTask for a task of that repository")]
async fn intake_down(w: &mut PlowWorld) {
    let caller = w.hand_started_ci();
    let body = w.intake_body(ids::BASE);
    w.intake(body, caller).await;
}

#[given("a repository whose default branch has a protection rule that lets people with write permission push to it")]
async fn weak_protection(w: &mut PlowWorld) {
    w.host.with(|s| {
        if let Some(b) = s
            .repos
            .get_mut(ids::REPO)
            .and_then(|r| r.branches.get_mut("main"))
        {
            b.protection.protected = false;
            b.protection.reason = Some("rule main-dev-push lets developers push to main".into());
        }
    });
    w.vars.insert("expect-named".into(), "main-dev-push".into());
}

#[when("the driver calls intakeTask with the head of that branch")]
async fn intake_head(w: &mut PlowWorld) {
    let caller = w.hand_started_ci();
    let body = w.intake_body(&w.main_head());
    w.intake(body, caller).await;
}

#[given("a task with plow merge on whose pull request met every merge condition at the commit the bot-applier made from the verdict")]
async fn merge_ready(w: &mut PlowWorld) {
    w.new_base_profile(&family::profile_yaml("").replace("merge: off", "merge: on"));
    w.verified_reviewed_task().await;
    w.approve(ids::LEAD);
}

#[given("a commit pushed to the head branch after the core read the head")]
async fn push_before_merge(w: &mut PlowWorld) {
    w.host.with(|s| s.faults.push_before_merge = true);
}

#[when("the merge step run calls mergeTask")]
async fn merge_run_calls(w: &mut PlowWorld) {
    let attempt = w.var("attempt");
    w.run_step(&attempt, "merge").await;
}

#[then("the code host refuses the merge because the head moved, and plow answers 409 with the code precondition_failed")]
async fn head_moved_refused(w: &mut PlowWorld) {
    w.last().clone().assert_refused(409, "precondition_failed");
    assert!(
        w.recorder.count("mergeAtHead") > 0,
        "plow never asked the code host to merge at the expected head"
    );
    let expected = w.var("commit");
    let asked = w
        .recorder
        .of("mergeAtHead")
        .iter()
        .any(|c| c.args.get("expectedHead") == Some(&json!(expected)));
    assert!(
        asked,
        "plow did not send the commit the bot-applier made from the verdict as the expected head"
    );
}

#[given("a task that waits for a person, and a `/plow retry` comment written by an account the code host reports as a bot, whose name reads like a person's")]
async fn bot_named_person(w: &mut PlowWorld) {
    w.waiting_issue_task().await;
    w.host.with(|s| {
        s.actor("u-janedoe", Some(ActorKind::Bot));
        s.actor_names.insert("u-janedoe".into(), "Jane Doe".into());
        s.grant(ids::REPO, "u-janedoe", Some(PermissionLevel::Write));
    });
    let c = w.comment_on_issue("u-janedoe", "/plow retry");
    w.vars.insert("comment".into(), c);
}

#[given("a repository whose approval policy was changed after a task's pull request opened, so that an approval by the bot would now count on a pull request the bot itself opened")]
async fn posture_changed(w: &mut PlowWorld) {
    w.applied_attempt().await;
    w.host.with(|s| {
        if let Some(p) = s
            .repos
            .get_mut(ids::REPO)
            .and_then(|r| r.bot_posture.as_mut())
        {
            p.approval_counts_on_own_pull_requests = true;
        }
    });
    w.remember_writes();
}

#[when("a person merges that pull request in a way that does not match the record, and the sweep reconciles it")]
async fn mismatched_merge_swept(w: &mut PlowWorld) {
    // The requester merges their own task with no approval from anybody else: a mismatch of the
    // merge itself (PLOW-RECONCILE).
    w.person_merges(ids::REQUESTER);
    let r = w.scheduled_sweep().await;
    assert_eq!(r.status, 200, "the sweep did not run; {}", r.describe());
}

#[then("the bot-applier sets the `needs-human` marker, opens the issue that names the mismatch and, for a mismatch of the merge itself, the revert pull request")]
async fn calls_person(w: &mut PlowWorld) {
    let number = w.var("pull-request");
    assert!(
        w.host
            .markers_on(ids::REPO, &number)
            .iter()
            .any(|m| m == "needs-human"),
        "no needs-human marker on the pull request"
    );
    let issues = w.recorder.of("openIssue");
    assert!(
        issues.iter().any(|c| c.args.to_string().contains(&number)),
        "no issue names the mismatch of pull request {number}"
    );
    let revert = w.recorder.of("openRevertPullRequest");
    assert!(
        revert
            .iter()
            .any(|c| c.args.pointer("/pullRequest/number") == Some(&json!(number))),
        "no revert pull request was opened"
    );
}

#[then("plow pushes no patch to that repository and takes no new task there until the posture allows it")]
async fn no_push_no_task(w: &mut PlowWorld) {
    assert_eq!(
        w.recorder.count("push").to_string(),
        w.var("push-before"),
        "plow pushed while the posture forbade it"
    );
    w.new_base("");
    let sha = w.var("base");
    let caller = w.hand_started_ci();
    let body = w.intake_body(&sha);
    let r = w.intake(body, caller).await;
    r.assert_refused(409, "precondition_failed");
}

#[given("a repository whose approval policy would count an approval by the bot on other people's pull requests, and not on one the bot itself opened")]
async fn others_only(w: &mut PlowWorld) {
    w.host.with(|s| {
        if let Some(p) = s
            .repos
            .get_mut(ids::REPO)
            .and_then(|r| r.bot_posture.as_mut())
        {
            p.approval_counts_on_others_pull_requests = true;
            p.approval_counts_on_own_pull_requests = false;
        }
    });
}

#[when("the driver calls intakeTask for a change of that repository that meets every other condition of intake")]
async fn intake_good(w: &mut PlowWorld) {
    let caller = w.hand_started_ci();
    let body = w.intake_body(ids::BASE);
    w.intake(body, caller).await;
}

#[then("plow answers 201 with the task")]
async fn answers_201_task(w: &mut PlowWorld) {
    let r = w.last().clone();
    r.assert_status(201);
    assert!(
        r.field("/id").and_then(Value::as_str).is_some(),
        "{}",
        r.describe()
    );
}

#[given("a task that waits for a person, and a person who holds write permission in the repository only through membership of its namespace")]
async fn namespace_member(w: &mut PlowWorld) {
    w.waiting_issue_task().await;
    w.host.with(|s| {
        s.actor("u-ns", Some(ActorKind::Person));
        s.namespace_permissions
            .insert((ids::TEAM_NS.into(), "u-ns".into()), PermissionLevel::Write);
    });
}

#[when("that person comments `/plow retry` and the driver calls postCommand for the comment")]
async fn ns_member_retries(w: &mut PlowWorld) {
    let c = w.comment_on_issue("u-ns", "/plow retry");
    w.post_comment_command(&c).await;
}

#[given("an attempts repository whose CI gives each job a credential that can push, although the host has a setting that turns that right off")]
async fn pushing_job_credential(w: &mut PlowWorld) {
    w.take_task().await;
    w.host.with(|s| {
        if let Some(p) = s.ci_projects.get_mut(ids::ATTEMPTS_PROJECT) {
            p.hardening_failing
                .insert(4, "the job token can push to the repository".into());
        }
    });
    w.vars
        .insert("expect-named".into(), "the job token can push".into());
    w.vars
        .insert("runs-before".into(), w.core_runs_started().to_string());
}

#[when("the driver calls createAttempt for a task of the team that owns that attempts repository")]
async fn create_hardening(w: &mut PlowWorld) {
    w.vars.insert(
        "register-before".into(),
        w.recorder.count("registerAttempt").to_string(),
    );
    w.create_attempt("code", &["1.1"], json!({})).await;
}

#[given("a team's attempts repository with a running attempt, which passed the hardening check when the attempt started, and whose protected branch has since been opened to pushes from people with write permission")]
async fn hardening_lapsed(w: &mut PlowWorld) {
    w.take_task().await;
    w.running_attempt_of_task().await;
    w.host.with(|s| {
        if let Some(p) = s.ci_projects.get_mut(ids::ATTEMPTS_PROJECT) {
            p.hardening_failing
                .insert(1, "people with write permission may push to main".into());
        }
        if let Some(b) = s
            .repos
            .get_mut(ids::ATTEMPTS_REPO)
            .and_then(|r| r.branches.get_mut("main"))
        {
            b.protection.protected = false;
            b.protection.reason = Some("rule attempts-dev-push".into());
        }
    });
}

#[when("the scheduled sweep runs the hardening check of that repository again")]
async fn sweep_hardening(w: &mut PlowWorld) {
    w.scheduled_sweep().await;
}

#[then("plow revokes that attempt on the gateway, naming the hardening item that failed")]
async fn revoked_naming(w: &mut PlowWorld) {
    let r = w.last().clone();
    r.assert_status(200);
    let attempt = w.var("attempt");
    let revoked = w
        .recorder
        .of("revokeAttemptKey")
        .iter()
        .any(|c| c.args.get("attemptId") == Some(&json!(attempt)));
    assert!(
        revoked,
        "the running attempt was not revoked on the gateway"
    );
    let failed = r
        .field("/attemptsRepositoriesFailed")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let named = failed.iter().any(|f| {
        f.get("repository")
            .and_then(Value::as_str)
            .map(|x| x.ends_with(ids::ATTEMPTS_REPO))
            .unwrap_or(false)
            && f.get("failed")
                .map(|x| x.to_string().contains("write"))
                .unwrap_or(false)
    });
    assert!(
        named,
        "the sweep does not name the failed hardening item of the attempts repository; {}",
        r.describe()
    );
}

#[then("plow starts no attempt in that repository until the check passes")]
async fn no_attempt_until_pass(w: &mut PlowWorld) {
    w.fresh_task_with("").await;
    let runs = w.core_runs_started();
    let r = w.create_attempt("code", &["1.1"], json!({})).await;
    r.assert_refused(409, "precondition_failed");
    assert_eq!(
        w.core_runs_started(),
        runs,
        "a run was started in the failing attempts repository"
    );
}

#[given("an installation with no tracker configured, and a merge whose head is not the commit the bot-applier made from the verdict")]
async fn no_tracker_bad_merge(w: &mut PlowWorld) {
    w.deployment.tracker = false;
    w.applied_attempt().await;
    let number = w.var("pull-request");
    w.host.with(|s| {
        let sha = s.fresh_id("c");
        if let Some(p) = s
            .pull_requests
            .get_mut(&(ids::REPO.to_string(), number.clone()))
        {
            let branch = p.head_branch.clone();
            p.head = sha.clone();
            p.state = PullRequestState::Merged;
            p.merged_by = Some(ids::BOT.into());
            p.merged_head = Some(sha.clone());
            p.base_head_before = Some(ids::BASE.into());
            let _ = branch;
        }
    });
}

#[when("the driver calls reconcileMerge for that merge")]
async fn reconcile_that(w: &mut PlowWorld) {
    w.reconcile().await;
}

#[then("plow answers 200 with the outcome mismatch")]
async fn outcome_mismatch(w: &mut PlowWorld) {
    let r = w.last().clone();
    r.assert_status(200);
    assert_eq!(
        r.field("/outcome"),
        Some(&json!("mismatch")),
        "{}",
        r.describe()
    );
}

#[then("the bot-applier writes the mismatch into a comment on the pull request, sets the `needs-human` marker, and opens no issue")]
async fn comment_not_issue(w: &mut PlowWorld) {
    let number = w.var("pull-request");
    let commented = w
        .recorder
        .of("postComment")
        .iter()
        .any(|c| c.args.pointer("/target/pull_request/number") == Some(&json!(number)));
    assert!(
        commented,
        "no comment on the pull request names the mismatch"
    );
    assert!(
        w.host
            .markers_on(ids::REPO, &number)
            .iter()
            .any(|m| m == "needs-human"),
        "no needs-human marker"
    );
    assert_eq!(
        w.recorder.count("openIssue"),
        0,
        "an issue was opened although no tracker is configured"
    );
}
