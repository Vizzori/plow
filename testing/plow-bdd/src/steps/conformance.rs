//! PLOW-ARCH-ADAPTER-CONFORMANCE: the scenarios about adapters run the conformance suite; the
//! ones about the core run it end to end against the in-memory host.

use cucumber::{given, then, when};
use plow_conformance::{checks, memory::MemoryFixture, Report};
use plow_ports::manifest::{ClaimHolds, ClaimSource};
use serde_json::json;

use crate::drive::{artifact, patch, report};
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
    // Every call the core made to a code host or CI reached the in-memory host; the core's
    // config names no other adapter.
    let cfg = std::fs::read_to_string(
        w.core
            .as_ref()
            .map(|c| c.config_path.clone())
            .expect("the core runs"),
    )
    .expect("the deployment config");
    assert!(
        !cfg.contains("adapter = \"")
            || cfg.matches("adapter = \"memory\"").count() == cfg.matches("adapter = \"").count(),
        "an adapter other than memory is configured"
    );
    assert!(w.recorder.calls().iter().any(|c| c.service == "memhost"));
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
    w.take_task_attempt_any().await;
}

#[then("plow refuses to load it, naming the field")]
async fn refuses_profile(w: &mut PlowWorld) {
    let log = std::fs::read_to_string(w.dir.join("core.log")).unwrap_or_default();
    assert!(
        log.contains("workload identity profile") && log.contains("project"),
        "the core's log does not say that it refused the profile for the field project:\n{log}"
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
    let art = artifact(Some(patch(&[("src/thing.rs", "pub fn added() {}")])), rep);
    let attempt = w.attempt_with("code", &["1.1"], &art).await;
    w.run_step(&attempt, "validate").await.assert_status(200);
    let a = w.run_step(&attempt, "apply").await;
    a.assert_status(200);
    w.vars
        .insert("pull-request".into(), a.str_field("/pullRequest"));
}

#[then("the comment holds plow's templated text only, and no text the agent wrote")]
async fn templated_only(w: &mut PlowWorld) {
    let number = w.var("pull-request");
    let (body, comments) = w.host.with(|s| {
        let body = s
            .pr(ids::REPO, &number)
            .map(|p| p.body.clone())
            .unwrap_or_default();
        let comments: Vec<String> = s
            .comments
            .values()
            .filter(|c| c.on == format!("pr:{number}"))
            .map(|c| c.body.clone())
            .collect();
        (body, comments)
    });
    assert!(
        !body.contains("AGENT-TEXT-7f3a"),
        "the pull request holds the agent's text: {body}"
    );
    for c in comments {
        assert!(
            !c.contains("AGENT-TEXT-7f3a"),
            "a comment holds the agent's text: {c}"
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
    let art = artifact(Some(patch(&[("src/thing.rs", "pub fn added() {}")])), rep);
    let attempt = w.attempt_with("code", &["1.1"], &art).await;
    w.run_step(&attempt, "validate").await.assert_status(200);
    let a = w.run_step(&attempt, "apply").await;
    a.assert_status(200);
    w.vars
        .insert("pull-request".into(), a.str_field("/pullRequest"));
}

#[then("the host runs no command from the comment")]
async fn no_command_runs(w: &mut PlowWorld) {
    let number = w.var("pull-request");
    let texts = w.host.with(|s| {
        let mut t: Vec<String> = s
            .comments
            .values()
            .filter(|c| c.on == format!("pr:{number}"))
            .map(|c| c.body.clone())
            .collect();
        t.extend(s.pr(ids::REPO, &number).map(|p| p.body.clone()));
        t
    });
    for t in texts {
        for line in t.lines() {
            let l = line.trim_start();
            assert!(
                !(l.starts_with("/approve") || l.starts_with("/merge")),
                "a line the host would run is left active: {line:?}"
            );
        }
    }
}

#[then("the pull request has no new approval and is not merged")]
async fn no_approval_no_merge(w: &mut PlowWorld) {
    let number = w.var("pull-request");
    let (approvals, state) = w.host.with(|s| {
        s.pr(ids::REPO, &number)
            .map(|p| (p.approvals.len(), p.state))
            .unwrap_or((0, plow_ports::code_host::PullRequestState::Open))
    });
    assert_eq!(approvals, 0);
    assert_eq!(state, plow_ports::code_host::PullRequestState::Open);
    let _ = json!({});
}
