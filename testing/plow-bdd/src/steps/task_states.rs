//! PLOW-TASK-STATES: four states, and only a person moves a task out of a wait.

use cucumber::{gherkin::Step, given, then, when};
use serde_json::{json, Value};

use crate::api::Caller;
use crate::drive::{artifact, report};
use crate::family::ids;
use crate::steps::common::rows;
use crate::PlowWorld;

#[given("a task that waits for a person because its patch touched a protected path")]
async fn waits_protected_path(w: &mut PlowWorld) {
    w.take_task().await;
    let art = artifact(
        Some(w.patch(&[(".memory-ci.yml", "jobs: {evil: {}}")])),
        report("patch"),
    );
    let attempt = w.attempt_with("code", &["1.1"], &art).await;
    let r = w.run_step(&attempt, "validate").await;
    r.assert_refused(422, "protected_path");
}

#[when("the driver calls getTask")]
async fn driver_get_task(w: &mut PlowWorld) {
    let before = w.journal_text().await;
    w.vars.insert(
        "journal-before".into(),
        serde_json::to_string(&before).unwrap_or_default(),
    );
    w.get_task().await;
}

#[then("plow answers 200 with the state waiting_for_person, the kind protected_path and the person asked")]
async fn answers_waiting_protected(w: &mut PlowWorld) {
    let r = w.last().clone();
    r.assert_status(200);
    assert_eq!(
        r.field("/state"),
        Some(&json!("waiting_for_person")),
        "{}",
        r.describe()
    );
    assert_eq!(
        r.field("/waitingFor/kind"),
        Some(&json!("protected_path")),
        "{}",
        r.describe()
    );
    // A protected path asks a person with write permission, who makes the change (PLOW-WAITING).
    assert_eq!(
        r.field("/waitingFor/addressee"),
        Some(&json!("member")),
        "{}",
        r.describe()
    );
}

#[then("the journal is unchanged by the read")]
async fn journal_unchanged(w: &mut PlowWorld) {
    let after = serde_json::to_string(&w.journal_text().await).unwrap_or_default();
    assert_eq!(
        after,
        w.var("journal-before"),
        "the read changed the journal"
    );
}

#[given("a task that waits for a person because it repeated its last attempt")]
async fn waits_no_progress(w: &mut PlowWorld) {
    w.take_task().await;
    let mut rep = report("patch");
    rep.failing_tests = vec!["tests::thing".into()];
    let art = artifact(Some(w.patch(&[("src/thing.rs", "pub fn same() {}")])), rep);
    w.attempt_with("code", &["1.1"], &art).await;
    w.attempt_with("code", &["1.1"], &art).await;
    let r = w.create_attempt("code", &["1.1"], json!({})).await;
    r.assert_refused(422, "no_progress");
    let t = w.get_task().await;
    assert_eq!(
        t.field("/state"),
        Some(&json!("waiting_for_person")),
        "the arrangement needs a waiting task; {}",
        t.describe()
    );
    assert_eq!(
        t.field("/waitingFor/kind"),
        Some(&json!("no_progress")),
        "{}",
        t.describe()
    );
}

#[when("a person with the right comments `/plow retry` and plow applies it")]
async fn person_retries(w: &mut PlowWorld) {
    // The task has no pull request and no issue, so the person answers with their own token
    // (PLOW-COMMANDS); the right is the same as for a comment. The person is not the requester,
    // so that the journal's record names somebody the intake did not.
    let before = w.journal_text().await;
    w.vars.insert(
        "journal-before".into(),
        serde_json::to_string(&before).unwrap_or_default(),
    );
    let r = w
        .person_command(ids::LEAD, "/plow retry", Some("try a different approach"))
        .await;
    r.assert_status(200);
    assert_eq!(
        r.field("/outcome"),
        Some(&json!("applied")),
        "{}",
        r.describe()
    );
}

#[then("the task is open again")]
async fn task_open_again(w: &mut PlowWorld) {
    let r = w.get_task().await;
    assert_eq!(
        r.field("/state"),
        Some(&json!("open")),
        "the task is not open; {}",
        r.describe()
    );
}

#[then("the journal records the move with the comment's author")]
async fn journal_records_move(w: &mut PlowWorld) {
    let task = w.var("task");
    let before: Vec<String> = serde_json::from_str(&w.var("journal-before")).unwrap_or_default();
    let rows: Vec<String> = w
        .journal_text()
        .await
        .into_iter()
        .filter(|r| !before.contains(r))
        .collect();
    let found = rows
        .iter()
        .any(|r| r.contains(&task) && r.contains(ids::LEAD) && r.contains("open"));
    assert!(
        found,
        "no journal row added by the answer records the task's move to open with its author {}; new rows: {rows:#?}",
        ids::LEAD
    );
}

#[given("a task a person stopped with `/plow stop`")]
async fn task_stopped(w: &mut PlowWorld) {
    w.take_task().await;
    let r = w.person_command(ids::MEMBER, "/plow stop", None).await;
    assert_eq!(
        r.status,
        200,
        "the arrangement needs a stopped task; {}",
        r.describe()
    );
}

#[when("a person with write permission comments `/plow retry` on it")]
async fn member_retries(w: &mut PlowWorld) {
    w.person_command(ids::MEMBER, "/plow retry", None).await;
}

#[then("the task stays stopped")]
async fn stays_stopped(w: &mut PlowWorld) {
    let r = w.get_task().await;
    assert_eq!(
        r.field("/state"),
        Some(&json!("stopped")),
        "{}",
        r.describe()
    );
}

#[given("a task whose units all passed verify and plumb's review, and whose pull request a person merged")]
async fn merged_verified_task(w: &mut PlowWorld) {
    w.verified_reviewed_task().await;
    w.approve(ids::LEAD);
    w.person_merges(ids::LEAD);
}

#[when("the merge is reconciled as a match")]
async fn reconciled_match(w: &mut PlowWorld) {
    let r = w.reconcile().await;
    r.assert_status(200);
    assert_eq!(
        r.field("/outcome"),
        Some(&json!("match")),
        "{}",
        r.describe()
    );
}

#[then("the task is done")]
async fn task_done(w: &mut PlowWorld) {
    let r = w.get_task().await;
    assert_eq!(r.field("/state"), Some(&json!("done")), "{}", r.describe());
}

#[given("a task of a repository")]
async fn a_task(w: &mut PlowWorld) {
    w.take_task().await;
}

#[when("a caller calls getTask in each case below")]
async fn get_task_cases(w: &mut PlowWorld, step: &Step) {
    let task = w.var("task");
    for (name, status, code) in rows(step) {
        let (caller, id) = match name.as_str() {
            "the call carries no valid token" => (Caller::Garbage, task.clone()),
            "the caller cannot read the task's repository" => {
                (w.person(ids::OUTSIDER), task.clone())
            }
            "no task has that id" => (w.team_ci(json!({})), "no-such-task".to_string()),
            other => panic!("unmapped case: {other}"),
        };
        let runs = w.mark();
        let r = w
            .call("GET", &format!("/v1/tasks/{id}"), None, caller)
            .await;
        w.case(&name, status, &code, Some(r), runs);
    }
}

impl PlowWorld {
    /// A task whose code attempt covers all its units, was applied, passed verify and has plumb's
    /// completed review at its head. Needs plumb's model-free checks to go green.
    pub async fn verified_reviewed_task(&mut self) {
        self.verified_reviewed_units(&["1.1", "1.2"]).await;
    }

    /// The same, for a code attempt that covers only these units.
    pub async fn verified_reviewed_units(&mut self, units: &[&str]) {
        self.take_task().await;
        let art = artifact(
            Some(self.patch(&[("src/thing.rs", "pub fn added() {}")])),
            report("patch"),
        );
        let attempt = self.attempt_with("code", units, &art).await;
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
        let v = self.verify_with(&attempt, "passed").await;
        assert_eq!(
            v.field("/verification"),
            Some(&json!("passed")),
            "the arrangement needs verify passed; {}",
            v.describe()
        );
        self.review_completed().await;
    }

    /// plumb answers a completed review for the pull request's head, and the driver records it.
    pub async fn review_completed(&mut self) {
        let number = self.var("pull-request");
        let head = self
            .host
            .with(|s| s.pr(ids::REPO, &number).map(|p| p.head.clone()))
            .unwrap_or_default();
        self.plumb.with(|p| {
            p.answers.insert(
                head.clone(),
                plow_fakes::plumb::PlumbAnswer::Completed {
                    findings: vec![],
                    audit: "none".into(),
                    confidence: 0.95,
                },
            )
        });
        self.host.with(|s| {
            if let Some(p) = s
                .pull_requests
                .get_mut(&(ids::REPO.to_string(), number.clone()))
            {
                p.checks_state = "success".into();
            }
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
        assert_eq!(
            r.status,
            200,
            "the arrangement needs plumb's completed review; {}",
            r.describe()
        );
        let _: Value = r.body;
    }
}
