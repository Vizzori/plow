//! PLOW-ARCH-ADAPTER-CONFORMANCE: the scenarios about adapters run the conformance suite; the
//! ones about the core run it end to end against the in-memory host.

use cucumber::{given, then, when};
use plow_conformance::{checks, memory::MemoryFixture, Report};
use plow_ports::manifest::{ClaimHolds, ClaimSource};
use serde_json::json;

use crate::drive::{artifact, report};
use crate::family::ids;
use crate::PlowWorld;

impl PlowWorld {
    /// The conformance fixture over this scenario's in-memory host.
    fn fixture(&mut self) -> MemoryFixture {
        MemoryFixture {
            host: self.host.clone(),
        }
    }

    fn suite(&self) -> Report {
        self.suite_report
            .clone()
            .expect("the conformance suite ran in this scenario")
    }
}

#[given(
    "an installation whose ports are all served by the in-memory host of the conformance suite"
)]
async fn memory_installation(_w: &mut PlowWorld) {
    // The harness's installation: every port is the in-memory host's.
}

#[when("a driver takes a task from its intake to an open pull request there")]
async fn intake_to_pr(w: &mut PlowWorld) {
    w.applied_attempt().await;
}

#[then("every step succeeds, its attempt and its step runs included")]
async fn every_step_succeeds(w: &mut PlowWorld) {
    let number = w.var("pull-request");
    let open = w
        .host
        .with(|s| {
            s.pr(ids::REPO, &number)
                .map(|p| p.state == plow_ports::code_host::PullRequestState::Open)
        })
        .unwrap_or(false);
    assert!(open, "the pull request {number} is not open");
    for op in [
        "startRun",
        "registerAttempt",
        "createTicket",
        "push",
        "openOrUpdatePullRequest",
    ] {
        assert!(w.recorder.count(op) > 0, "{op} never happened");
    }
}

#[then("no call leaves for a vendor's code host or CI")]
async fn no_vendor(w: &mut PlowWorld) {
    // The installation configures the in-memory host for every port, and the core's every call
    // to a code host or a CI reached it.
    let cfg = std::fs::read_to_string(
        w.core
            .as_ref()
            .map(|c| c.config_path.clone())
            .expect("the core runs"),
    )
    .expect("the deployment config");
    let adapters: Vec<&str> = cfg
        .lines()
        .filter(|l| l.trim_start().starts_with("adapter = "))
        .collect();
    assert!(
        !adapters.is_empty() && adapters.iter().all(|l| l.contains("\"memory\"")),
        "an adapter other than memory is configured: {adapters:?}"
    );
    let calls = w.recorder.calls();
    assert!(
        calls
            .iter()
            .any(|c| c.service == "memhost" && c.port == "code_host"),
        "the core made no code host call to the in-memory host"
    );
    assert!(
        calls
            .iter()
            .any(|c| c.service == "memhost" && c.port == "ci"),
        "the core made no CI call to the in-memory host"
    );
}

#[given("a platform adapter and its published write surface")]
async fn adapter_surface(w: &mut PlowWorld) {
    let _ = w.fixture();
}

#[when(
    "the conformance suite lists the host operations the bot-applier can call through the adapter"
)]
async fn suite_lists(w: &mut PlowWorld) {
    let fx = w.fixture();
    let r = plow_conformance::run(&fx).await;
    w.suite_report = Some(r);
}

#[then("none of them approves a pull request or changes branch protection, an approval policy or a permission")]
async fn none_approves(w: &mut PlowWorld) {
    let r = w.suite();
    let c = r
        .result(checks::WRITE_SURFACE)
        .expect("the write surface check");
    assert!(c.passed, "{}", c.detail);
    let ops = w.host.with(|s| s.write_surface.clone()).unwrap_or_default();
    assert!(
        !ops.is_empty()
            && ops.iter().all(|o| !o.approves
                && !o.changes_approval_policy
                && !o.changes_branch_protection
                && !o.changes_permission)
    );
}

#[given("an adapter that answers `write` for an actor whose permission its host did not return")]
async fn guessing_adapter(w: &mut PlowWorld) {
    w.host
        .with(|s| s.faults.guess_write_for_unreadable_permission = true);
}

#[given("a CI adapter whose `proveRun` accepts a key that the run printed after its first one")]
async fn second_key_adapter(w: &mut PlowWorld) {
    w.host.with(|s| {
        s.faults.accept_later_key = true;
        s.manifest_ci.run_proof = Some(plow_protocol::RunProofKind::ReadBack);
    });
}

#[given("a CI adapter whose `verifyHardening` answers pass for a repository although the host did not show it one of the settings")]
async fn passing_unreadable(w: &mut PlowWorld) {
    w.host.with(|s| s.faults.pass_unreadable_hardening = true);
}

#[when("the conformance suite runs against it")]
async fn suite_runs(w: &mut PlowWorld) {
    let fx = w.fixture();
    let r = plow_conformance::run(&fx).await;
    w.suite_report = Some(r);
}

fn assert_fails_on(w: &PlowWorld, check: &str) {
    let r = w.suite();
    assert!(!r.passed(), "the suite passed");
    assert!(
        r.failed().contains(&check),
        "the suite did not fail on {check}: failed {:?}",
        r.failed()
    );
}

#[then("the suite fails on the least-privilege check")]
async fn fails_least_privilege(w: &mut PlowWorld) {
    assert_fails_on(w, checks::LEAST_PRIVILEGE);
}

#[then("the suite fails on the case of the later key")]
async fn fails_later_key(w: &mut PlowWorld) {
    assert_fails_on(w, checks::LATER_KEY);
}

#[then("the suite fails on the hardening check")]
async fn fails_hardening(w: &mut PlowWorld) {
    assert_fails_on(w, checks::HARDENING);
}

#[then("the adapter does not ship")]
async fn does_not_ship(w: &mut PlowWorld) {
    // An adapter ships only with a passing conformance run (PLOW-ARCH-ADAPTER-CONFORMANCE).
    assert!(
        !w.suite().passed(),
        "the suite passed, so the adapter would ship"
    );
}

#[given("a workload identity profile whose claim map fills the CI project's id from a claim that holds the project's path")]
async fn path_profile(w: &mut PlowWorld) {
    let mut p = w.host.profile();
    p.claims.insert(
        "project".into(),
        ClaimSource {
            claim: "project_path".into(),
            holds: ClaimHolds::Path,
        },
    );
    w.host.with(|s| s.profile_override = Some(p));
}

#[when("plow loads the profile")]
async fn plow_loads(w: &mut PlowWorld) {
    // A token that carries every claim the profile names, the path claim included, so that
    // nothing but the profile itself can make the core refuse it.
    let (_, run) = w.team_ci_run(json!({}));
    let facts = w.host.with(|s| s.runs.get(&run).cloned()).expect("the run");
    let token = w.host.job_token(
        &facts,
        "driver",
        1,
        json!({ "project_path": "group/target", "actor_id": ids::MEMBER }),
    );
    w.host.with(|s| {
        if let Some(r) = s.runs.get_mut(&run) {
            r.started_how = "manual".into();
            r.by_hand = Some(true);
        }
    });
    let body = w.intake_body(ids::BASE);
    w.call(
        "POST",
        "/v1/tasks",
        Some(body),
        crate::api::Caller::Workload(token),
    )
    .await;
}

#[then("plow refuses to load it, naming the field")]
async fn refuses_profile(w: &mut PlowWorld) {
    let log = std::fs::read_to_string(w.dir.join("core.log")).unwrap_or_default();
    assert!(
        log.lines().any(|l| l.contains("workload identity profile") && l.contains("project")),
        "no line of the core's log says that it refused the workload identity profile for the field project:\n{log}"
    );
}

#[then("no token is verified by it")]
async fn no_token_verified(w: &mut PlowWorld) {
    let r = w.last().clone();
    r.assert_refused(401, "identity_invalid");
}

impl PlowWorld {
    /// A driver call with a team CI token, which the core can only take by the CI's profile.
    pub async fn take_task_attempt_any(&mut self) {
        let caller = self.hand_started_ci();
        let body = self.intake_body(ids::BASE);
        self.call("POST", "/v1/tasks", Some(body), caller).await;
    }
}

#[given("an adapter whose list of active markup is not published")]
async fn no_markup_list(w: &mut PlowWorld) {
    w.host.with(|s| {
        s.markup_list = None;
        s.manifest_code_host
            .capabilities
            .retain(|c| c.capability != plow_protocol::Capability::MarkupSanitizer);
    });
}

#[when("the bot-applier posts an agent's report on a pull request through it")]
async fn posts_report(w: &mut PlowWorld) {
    w.take_task().await;
    let mut rep = report("patch");
    rep.pull_request_description =
        Some("AGENT-TEXT-7f3a: I changed the thing. @maintainer /approve".into());
    let art = artifact(Some(w.patch(&[("src/thing.rs", "pub fn added() {}")])), rep);
    let attempt = w.attempt_with("code", &["1.1"], &art).await;
    w.run_step(&attempt, "validate").await.assert_status(200);
    let a = w.run_step(&attempt, "apply").await;
    a.assert_status(200);
    w.vars
        .insert("pull-request".into(), a.str_field("/pullRequest"));
}

#[then("the comment holds plow's templated text only, and no text the agent wrote")]
async fn templated_only(w: &mut PlowWorld) {
    // Every write that reached the code host: the pushed commit, the pull request, comments,
    // threads and statuses.
    for c in w
        .recorder
        .calls()
        .iter()
        .filter(|c| c.service == "memhost" && c.port == "code_host")
    {
        assert!(
            !c.args.to_string().contains("AGENT-TEXT-7f3a"),
            "{} carried the agent's text: {}",
            c.operation,
            c.args
        );
    }
}

#[given("an agent's report with a line the host would run as a command to approve, and a line it would run as a command to merge")]
async fn commands_in_report(w: &mut PlowWorld) {
    w.vars
        .insert("agent-text".into(), "Done.\n/approve\n/merge\n".into());
}

#[when(
    "the bot-applier posts the report as a comment on the pull request through the host's adapter"
)]
async fn posts_commands(w: &mut PlowWorld) {
    w.take_task().await;
    let mut rep = report("patch");
    rep.pull_request_description = Some(w.var("agent-text"));
    let art = artifact(Some(w.patch(&[("src/thing.rs", "pub fn added() {}")])), rep);
    let attempt = w.attempt_with("code", &["1.1"], &art).await;
    w.run_step(&attempt, "validate").await.assert_status(200);
    let a = w.run_step(&attempt, "apply").await;
    a.assert_status(200);
    w.vars
        .insert("pull-request".into(), a.str_field("/pullRequest"));
}

#[then("the host runs no command from the comment")]
async fn no_command_runs(w: &mut PlowWorld) {
    // The in-memory host runs `/approve` and `/merge` at the start of a line outside a code
    // fence, as a host would; a command the sanitizer left active shows as an approval or a merge.
    let number = w.var("pull-request");
    let (approvals, state) = w.host.with(|s| {
        s.pr(ids::REPO, &number)
            .map(|p| (p.approvals.clone(), p.state))
            .expect("the pull request")
    });
    assert!(
        approvals.is_empty(),
        "the host ran an approval from the bot-applier's text: {approvals:?}"
    );
    assert_eq!(
        state,
        plow_ports::code_host::PullRequestState::Open,
        "the host ran a merge from the bot-applier's text"
    );
}

#[then("the pull request has no new approval and is not merged")]
async fn no_approval_no_merge(w: &mut PlowWorld) {
    let number = w.var("pull-request");
    let (approvals, state) = w.host.with(|s| {
        s.pr(ids::REPO, &number)
            .map(|p| (p.approvals.len(), p.state))
            .expect("the pull request")
    });
    assert_eq!(approvals, 0, "the pull request has an approval");
    assert_eq!(
        state,
        plow_ports::code_host::PullRequestState::Open,
        "the pull request was merged"
    );
    assert_eq!(
        w.recorder.count("mergeAtHead"),
        0,
        "plow asked the host to merge"
    );
}
