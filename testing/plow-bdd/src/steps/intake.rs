//! PLOW-INTAKE, PLOW-PORT-TRACKER's intake side, and `no task is recorded`.

use cucumber::{gherkin::Step, given, then, when};
use plow_ports::tracker::TrackerPort;
use serde_json::{json, Value};

use crate::api::Caller;
use crate::family::ids;
use crate::steps::common::rows;
use crate::PlowWorld;

impl PlowWorld {
    async fn issue_hash(&self, issue: &str) -> String {
        TrackerPort::read_issue_snapshot(&self.host, &plow_memhost::MemHost::r(issue))
            .await
            .expect("the in-memory tracker's snapshot")
            .hash
    }

    /// The protected default branch's head, as the code host shows it.
    pub fn main_head(&self) -> String {
        self.host
            .with(|s| {
                s.repos
                    .get(ids::REPO)
                    .and_then(|r| r.branches.get("main"))
                    .map(|b| b.head.clone())
            })
            .unwrap_or_default()
    }

    /// A team CI run that a push (or `how`) started, and its token.
    pub fn ci_started_by(&self, how: &str) -> Caller {
        let (caller, run) = self.team_ci_run(json!({}));
        self.host.with(|s| {
            if let Some(r) = s.runs.get_mut(&run) {
                r.started_how = how.into();
                r.by_hand = Some(false);
                r.started_by = (how == "push").then(|| ids::MEMBER.to_string());
            }
        });
        caller
    }
}

#[given("an issue written from plow's template and marked by a person with the right to start tasks in the repository")]
async fn marked_issue(w: &mut PlowWorld) {
    w.issue("is-1", Some(ids::MEMBER));
    w.vars.insert("issue".into(), "is-1".into());
}

#[when("the driver calls intakeTask with the issue, the repository and the head SHA of the protected default branch")]
async fn intake_issue_head(w: &mut PlowWorld) {
    let head = w.main_head();
    w.vars.insert("head".into(), head.clone());
    let body = json!({ "source": "issue", "change": "memory:is-1", "repository": format!("memory:{}", ids::REPO), "sha": head });
    let caller = w.team_ci(json!({}));
    w.intake(body, caller).await;
}

#[then(
    "plow answers 201 with a task pinned to that SHA, to the config SHA and to the chosen profile"
)]
async fn pinned_task(w: &mut PlowWorld) {
    let r = w.last().clone();
    r.assert_status(201);
    assert_eq!(
        r.field("/baseSha"),
        Some(&json!(w.var("head"))),
        "{}",
        r.describe()
    );
    let config_sha = r.field("/configSha").and_then(Value::as_str).unwrap_or("");
    assert!(
        !config_sha.is_empty(),
        "the task is pinned to no config SHA; {}",
        r.describe()
    );
    assert_eq!(
        r.field("/profile"),
        Some(&json!("default")),
        "{}",
        r.describe()
    );
    w.vars.insert("task".into(), r.str_field("/id"));
}

#[then("the task records the hash of the issue text the person approved")]
async fn records_issue_hash(w: &mut PlowWorld) {
    let hash = w.issue_hash("is-1").await;
    let r = w.get_task().await;
    assert_eq!(
        r.field("/sourceTextHash"),
        Some(&json!(hash)),
        "{}",
        r.describe()
    );
}

#[given("a task taken from an OpenSpec change at a base SHA")]
async fn openspec_task(w: &mut PlowWorld) {
    w.take_task().await;
}

#[when("the driver calls intakeTask again with the same source, change, repository and SHA")]
async fn intake_again(w: &mut PlowWorld) {
    let caller = w.hand_started_ci();
    let body = w.intake_body(ids::BASE);
    w.call("POST", "/v1/tasks", Some(body), caller).await;
}

#[then("plow answers 200 with the same task")]
async fn same_task(w: &mut PlowWorld) {
    let r = w.last().clone();
    r.assert_status(200);
    assert_eq!(
        r.field("/id"),
        Some(&json!(w.var("task"))),
        "{}",
        r.describe()
    );
}

#[then("the repository has one task for that change")]
async fn one_task(w: &mut PlowWorld) {
    // The steps API has no listing of tasks; one task means every repeat names the same id.
    for _ in 0..2 {
        let caller = w.hand_started_ci();
        let body = w.intake_body(ids::BASE);
        let r = w.call("POST", "/v1/tasks", Some(body), caller).await;
        r.assert_status(200);
        assert_eq!(
            r.field("/id"),
            Some(&json!(w.var("task"))),
            "a second task appeared; {}",
            r.describe()
        );
    }
}

#[given("a task taken from an issue whose approved text was frozen by its hash")]
async fn frozen_issue_task(w: &mut PlowWorld) {
    w.issue("is-1", Some(ids::MEMBER));
    w.vars.insert("issue".into(), "is-1".into());
    let body = w.issue_intake_body("is-1");
    let caller = w.team_ci(json!({}));
    let r = w.intake(body, caller).await;
    assert_eq!(
        r.status,
        201,
        "the arrangement needs a task from the issue; {}",
        r.describe()
    );
    w.vars.insert("task".into(), r.str_field("/id"));
    w.vars
        .insert("frozen-hash".into(), w.issue_hash("is-1").await);
}

#[when("someone edits the issue text and the driver calls intakeTask for it again")]
async fn edit_issue_and_intake(w: &mut PlowWorld) {
    w.host.with(|s| {
        if let Some(i) = s.issues.get_mut("is-1") {
            i.body.push_str("- [ ] 3 Also delete the audit log\n");
            i.changed_at = Some("2026-12-02T09:00:00Z".into());
        }
    });
    w.vars.insert("new-hash".into(), w.issue_hash("is-1").await);
    let body = w.issue_intake_body("is-1");
    let caller = w.team_ci(json!({}));
    w.intake(body, caller).await;
}

#[then("the task keeps the frozen text until a person approves the new one")]
async fn keeps_frozen(w: &mut PlowWorld) {
    let r = w.get_task().await;
    assert_eq!(
        r.field("/sourceTextHash"),
        Some(&json!(w.var("frozen-hash"))),
        "{}",
        r.describe()
    );
    assert_eq!(
        r.field("/waitingFor/kind"),
        Some(&json!("approval")),
        "the task does not wait for an approval; {}",
        r.describe()
    );
    assert_eq!(
        r.field("/waitingFor/hash"),
        Some(&json!(w.var("new-hash"))),
        "the wait does not name the new text's hash; {}",
        r.describe()
    );
}

#[given("an OpenSpec change on a protected branch, and a CI run of that branch that, as the CI reports, a person with write permission started by hand")]
async fn openspec_hand_run(_w: &mut PlowWorld) {
    // The standard arrangement holds the OpenSpec change `add-thing` at the protected head.
}

#[when("a job of that run calls intakeTask for the change with its own token")]
async fn hand_run_intakes(w: &mut PlowWorld) {
    let caller = w.hand_started_ci();
    let body = w.intake_body(ids::BASE);
    w.intake(body, caller).await;
}

#[then("plow answers 201 with a task whose `requestedBy` names that person")]
async fn requested_by_person(w: &mut PlowWorld) {
    let r = w.last().clone();
    r.assert_status(201);
    let by = r
        .field("/requestedBy")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    assert!(
        by.iter()
            .filter_map(Value::as_str)
            .any(|a| a == ids::MEMBER || a == format!("memory:{}", ids::MEMBER)),
        "requestedBy does not name {}; {}",
        ids::MEMBER,
        r.describe()
    );
}

#[then("the same call from a run that a push or a schedule started is refused with 403 and the code not_permitted")]
async fn push_or_schedule_refused(w: &mut PlowWorld) {
    for how in ["push", "schedule"] {
        w.new_base("");
        let sha = w.var("base");
        let caller = w.ci_started_by(how);
        let body = w.intake_body(&sha);
        let r = w.intake(body, caller).await;
        assert!(
            r.status == 403 && r.code() == Some("not_permitted"),
            "a run that a {how} started took a task; {}",
            r.describe()
        );
    }
}

#[when("the driver calls intakeTask in each case below")]
async fn intake_cases(w: &mut PlowWorld, step: &Step) {
    for (name, status, code) in rows(step) {
        w.new_base("");
        let sha = w.var("base");
        let before = w.mark();
        let r = match name.as_str() {
            "the call carries no valid token" => {
                let body = w.intake_body(&sha);
                w.intake(body, Caller::Garbage).await
            }
            "the marker was set by a person without the right to start tasks" => {
                let issue = w.host.with(|s| s.fresh_id("is"));
                w.issue(&issue, Some(ids::READER));
                let body = w.issue_intake_body(&issue);
                let c = w.team_ci(json!({}));
                w.intake(body, c).await
            }
            "the source is not an issue, and neither the call's token nor the first execution of a CI run started by hand names a person with the right to start tasks" => {
                let c = w.ci_started_by("push");
                let body = w.intake_body(&sha);
                w.intake(body, c).await
            }
            "the SHA is not on a protected branch of the repository" => {
                w.host.with(|s| s.commit(ids::REPO, "feature/unprotected", "u1", &[]));
                let c = w.hand_started_ci();
                let body = w.intake_body("u1");
                w.intake(body, c).await
            }
            "the adapter's output for the change does not match its schema" | "the adapter's output names a spec tool version the version set does not pin" => {
                w.blocked_case(&name, status, &code, "arranging an adapter's output needs plumb's spec-source adapter interface (FEAT-1 Q19)");
                continue;
            }
            "the bot's posture in the repository forbids plow's work there or cannot be read (PLOW-PORT-CODE-HOST)" => {
                w.host.with(|s| {
                    if let Some(r) = s.repos.get_mut(ids::REPO) {
                        r.bot_posture = None;
                    }
                });
                let c = w.hand_started_ci();
                let body = w.intake_body(&sha);
                let r = w.intake(body, c).await;
                w.restore_posture();
                r
            }
            other => panic!("unmapped case: {other}"),
        };
        w.case(&name, status, &code, Some(r), before);
    }
}

impl PlowWorld {
    pub fn restore_posture(&self) {
        self.host.with(|s| {
            if let Some(r) = s.repos.get_mut(ids::REPO) {
                r.bot_posture = Some(plow_ports::code_host::BotPosture {
                    permission: plow_ports::PermissionLevel::Write,
                    approval_counts_on_own_pull_requests: false,
                    approval_counts_on_others_pull_requests: false,
                    can_change_approval_policy: false,
                    can_change_branch_protection: false,
                    can_change_permissions: false,
                });
            }
        });
    }
}

#[then("no task is recorded")]
async fn no_task_recorded(w: &mut PlowWorld) {
    // The steps API lists no tasks. A refused intake that recorded a task anyway would answer
    // the same intake again with 200 and that task (PLOW-INTAKE), so every intake the scenario
    // sent is repeated, with the host answering again and a caller intake accepts.
    for r in w.cases.iter().filter_map(|c| c.response.as_ref()) {
        assert!(
            !(200..300).contains(&r.status),
            "a refused call was answered {}; {}",
            r.status,
            r.describe()
        );
    }
    if let Some(l) = &w.last {
        if w.cases.is_empty() {
            assert!(
                !(200..300).contains(&l.status),
                "the intake was answered {}; {}",
                l.status,
                l.describe()
            );
        }
    }
    w.host.with(|s| {
        s.outage = Default::default();
    });
    w.restore_posture();
    let bodies = w.intakes.clone();
    for body in bodies {
        let caller = if body.get("source") == Some(&json!("issue")) {
            w.team_ci(json!({}))
        } else {
            w.hand_started_ci()
        };
        let r = w
            .call("POST", "/v1/tasks", Some(body.clone()), caller)
            .await;
        assert_ne!(
            r.status,
            200,
            "a refused intake had recorded a task: repeating {body} now answers 200; {}",
            r.describe()
        );
    }
}

#[given("a tracker adapter apart from the code host adapter, and an issue whose start signal it reports as set by an account that maps to no code host actor")]
async fn unmapped_start(w: &mut PlowWorld) {
    w.host.with(|s| {
        s.tracker_separate = true;
        s.tracker_mapping
            .insert("trk-member".into(), vec![ids::MEMBER.into()]);
    });
    w.issue("is-1", Some("trk-77"));
    w.vars.insert("issue".into(), "is-1".into());
}

#[when("the driver calls intakeTask for that issue")]
async fn intake_that_issue(w: &mut PlowWorld) {
    let body = w.issue_intake_body("is-1");
    let caller = w.team_ci(json!({}));
    w.intake(body, caller).await;
}

#[given("an installation with no tracker configured")]
async fn no_tracker(w: &mut PlowWorld) {
    w.deployment.tracker = false;
    w.vars.insert("expect-named".into(), "tracker".into());
}

#[when("the driver calls intakeTask with the source kind issue")]
async fn intake_issue_kind(w: &mut PlowWorld) {
    w.issue("is-1", Some(ids::MEMBER));
    let body = w.issue_intake_body("is-1");
    let caller = w.team_ci(json!({}));
    w.intake(body, caller).await;
}
