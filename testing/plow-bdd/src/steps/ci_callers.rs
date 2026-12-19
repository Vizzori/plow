//! PLOW-CI-CALLERS: a team's own CI calls plow with the token its CI signs.

use cucumber::{given, then, when};
use serde_json::json;

use crate::family::ids;
use crate::PlowWorld;

/// An issue written from plow's issue template. No feature gives the template yet; this body is
/// the suite's provisional form (an open question in docs/testing/test-design.md).
pub const ISSUE_BODY: &str =
    "<!-- plow:task v0 -->\n## Units\n- [ ] 1 Add the thing\n- [ ] 2 Test the thing\n";

impl PlowWorld {
    pub fn issue(&self, id: &str, starter: Option<&str>) {
        self.host.with(|s| {
            s.issues.insert(
                id.into(),
                plow_memhost::IssueFact {
                    id: id.into(),
                    repo: ids::REPO.into(),
                    body: ISSUE_BODY.into(),
                    attachments: vec![],
                    changed_at: Some("2026-12-01T10:00:00Z".into()),
                    author_account: ids::MEMBER.into(),
                    start_account: starter.map(str::to_string),
                    start_at: "2026-12-01T11:00:00Z".into(),
                    open: true,
                    title: "Add the thing".into(),
                },
            );
        });
    }
}

#[given("a CI whose tokens name the project, the run and the ref but not the job, and an issue whose start signal a person with write permission in the repository set")]
async fn no_job_claim(w: &mut PlowWorld) {
    w.issue("is-1", Some(ids::MEMBER));
    w.vars.insert(
        "token-extra".into(),
        json!({ "job": "__absent__" }).to_string(),
    );
}

#[when("a job of the repository's protected branch calls intakeTask and then createAttempt with its token")]
async fn intake_then_attempt(w: &mut PlowWorld) {
    let extra: serde_json::Value = serde_json::from_str(&w.var("token-extra")).unwrap_or_default();
    let caller = w.team_ci(extra.clone());
    let r = w
        .call(
            "POST",
            "/v1/tasks",
            Some(json!({ "source": "issue", "change": "memory:is-1", "repository": format!("memory:{}", ids::REPO), "sha": ids::BASE })),
            caller,
        )
        .await;
    w.responses.push(("intakeTask".into(), r.clone()));
    if let Some(id) = r.field("/id").and_then(|v| v.as_str()) {
        w.vars.insert("task".into(), id.into());
        let task = id.to_string();
        let caller = w.team_ci(extra);
        let a = w
            .call(
                "POST",
                &format!("/v1/tasks/{task}/attempts"),
                Some(json!({ "kind": "code", "units": ["1"], "idempotencyKey": "k-ci" })),
                caller,
            )
            .await;
        w.responses.push(("createAttempt".into(), a));
    }
}

#[then("plow answers 201 to each, with the task pinned to a commit on that branch")]
async fn created_each(w: &mut PlowWorld) {
    assert_eq!(
        w.responses.len(),
        2,
        "not both calls were made: {:?}",
        w.responses
            .iter()
            .map(|(n, r)| format!("{n}: {}", r.describe()))
            .collect::<Vec<_>>()
    );
    for (name, r) in &w.responses {
        assert_eq!(r.status, 201, "{name}: {}", r.describe());
    }
    let task = &w.responses[0].1;
    let base = task.str_field("/baseSha");
    let on_main = w.host.with(|s| {
        s.repos
            .get(ids::REPO)
            .and_then(|r| r.branches.get("main"))
            .map(|b| b.commits.contains(&base))
            .unwrap_or(false)
    });
    assert!(
        on_main,
        "the task is pinned to {base}, which is not on the protected branch"
    );
}

#[given("a repository whose protected default branch is `main`, and a tag also named `main` that a person with write permission created at a commit of an agent branch")]
async fn tag_named_main(w: &mut PlowWorld) {
    w.take_task().await;
    w.host.with(|s| {
        s.commit(ids::REPO, "agent/evil", "ev1", &[("src/evil.rs", "x")]);
        if let Some(r) = s.repos.get_mut(ids::REPO) {
            r.tags.insert(
                "main".into(),
                plow_memhost::Tag {
                    commit: "ev1".into(),
                    protected: false,
                },
            );
        }
    });
    w.vars.insert(
        "register-before".into(),
        w.recorder.count("registerAttempt").to_string(),
    );
}

#[when("a job of that tag's run calls createAttempt with its own token")]
async fn tag_run_creates(w: &mut PlowWorld) {
    let task = w.var("task");
    let caller = w.team_ci(json!({ "ref": "main", "ref_type": "tag", "workflow_sha": "ev1" }));
    w.call(
        "POST",
        &format!("/v1/tasks/{task}/attempts"),
        Some(json!({ "kind": "code", "units": ["1.1"], "idempotencyKey": "k-tag" })),
        caller,
    )
    .await;
}

#[given("a CI whose profile requires the id of the CI run, and a token of that CI that does not carry it")]
async fn token_without_run(w: &mut PlowWorld) {
    // The in-memory CI's profile requires `run`, which it fills from the claim `run_id`.
    assert!(w.host.profile().required.iter().any(|f| f == "run"));
    w.take_task().await;
    w.vars.insert(
        "register-before".into(),
        w.recorder.count("registerAttempt").to_string(),
    );
}

#[when("the team's CI calls createAttempt with that token")]
async fn create_without_run(w: &mut PlowWorld) {
    let task = w.var("task");
    let caller = w.team_ci(json!({ "run_id": "__absent__" }));
    w.call(
        "POST",
        &format!("/v1/tasks/{task}/attempts"),
        Some(json!({ "kind": "code", "units": ["1.1"], "idempotencyKey": "k-norun" })),
        caller,
    )
    .await;
}

#[given("an applied attempt with a signed verdict")]
async fn applied(w: &mut PlowWorld) {
    // The repository has no runnable tests, so the attempt's verification is needs_person: the
    // one state in which recordVerification is taken at all, and only from a person
    // (PLOW-VERIFY). A refusal of the team's CI then has no other cause.
    w.new_base_profile(
        &crate::family::profile_yaml("").replace("  test: [\"cargo test\"]\n", "  test: []\n"),
    );
    let attempt = w.applied_attempt().await;
    let a = w.verify_with(&attempt, "no_runnable_tests").await;
    assert_eq!(
        a.field("/verification"),
        Some(&json!("needs_person")),
        "the arrangement needs a verification a person records; {}",
        a.describe()
    );
    w.remember_verification().await;
}

#[when("a job of the team's CI calls recordVerification with its own token and the outcome passed")]
async fn ci_records_verification(w: &mut PlowWorld) {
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
