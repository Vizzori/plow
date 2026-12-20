//! PLOW-CAPABILITIES: a capability an adapter lacks turns its feature off, never on.

use cucumber::{given, then, when};
use serde_json::{json, Value};

use crate::family::{self, ids};
use crate::PlowWorld;

#[given("a task whose team turned plow merge on, a CI whose run proof is `signed`, and a repository whose approval policy the code host reports as not enforced")]
async fn merge_on_not_enforced(w: &mut PlowWorld) {
    w.company_layer("allowed", "");
    let profile = family::profile_yaml("").replace("merge: off", "merge: on");
    w.host.with(|s| {
        let sha = s.fresh_id("b");
        s.commit(
            ids::REPO,
            "main",
            &sha,
            &[(".plow/profiles/default.yaml", &profile)],
        );
        if let Some(r) = s.repos.get_mut(ids::REPO) {
            if let Some(p) = r.approval_policy.as_mut() {
                p.enforced = false;
            }
        }
    });
    let base = w
        .host
        .with(|s| {
            s.repos
                .get(ids::REPO)
                .and_then(|r| r.branches.get("main"))
                .map(|b| b.head.clone())
        })
        .unwrap_or_default();
    w.vars.insert("base".into(), base);
    w.verified_reviewed_task().await;
}

#[when("the driver calls requestStepRun for the step `merge` of a pull request that meets every other merge condition")]
async fn request_merge(w: &mut PlowWorld) {
    w.approve(ids::LEAD);
    let attempt = w.var("attempt");
    w.request_step(&attempt, "merge").await;
}

#[given("an adapter whose capabilities manifest declares `label_history` missing, and a pull request of a waiting task on which someone set the plow marker that releases it")]
async fn no_label_history(w: &mut PlowWorld) {
    // The manifest is set before the core starts, which may read it only then.
    w.host.with(|s| {
        s.manifest_code_host
            .capabilities
            .retain(|c| c.capability != plow_protocol::Capability::LabelHistory)
    });
    w.waiting_task_with_pull_request().await;
    w.marker_set_by(Some(ids::MEMBER));
}

#[given("an adapter whose capabilities manifest declares `label_history`, and a pull request of a waiting task on which the plow marker that releases it was set by an actor the code host's label history does not name")]
async fn unnamed_setter(w: &mut PlowWorld) {
    w.waiting_task_with_pull_request().await;
    w.marker_set_by(None);
}

#[when("the scheduled sweep calls sweepRepository")]
async fn scheduled_sweep(w: &mut PlowWorld) {
    w.scheduled_sweep().await;
}

#[then("the sweep applies no marker")]
async fn no_marker_applied(w: &mut PlowWorld) {
    let r = w.last().clone();
    r.assert_status(200);
    let commands = r
        .field("/commands")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let markers: Vec<&Value> = commands
        .iter()
        .filter(|c| c.get("command") == Some(&json!("marker")))
        .collect();
    assert!(
        markers
            .iter()
            .all(|c| c.get("outcome") != Some(&json!("applied"))),
        "the sweep applied a marker whose setter the host cannot name; {}",
        r.describe()
    );
    // The sweep found the marker and says it ignored it (SweepResult.commands lists markers it
    // applied or ignored), so a sweep that never looked at markers does not pass.
    assert!(
        markers
            .iter()
            .any(|c| c.get("outcome") == Some(&json!("ignored"))),
        "the sweep does not list the marker it ignored; {}",
        r.describe()
    );
}

#[then("the task still waits")]
async fn still_waits(w: &mut PlowWorld) {
    let r = w.get_task().await;
    assert_eq!(
        r.field("/state"),
        Some(&json!("waiting_for_person")),
        "{}",
        r.describe()
    );
}

/// The marker a person sets to release a waiting task. No requirement names it; this suite uses
/// `plow:retry` (an open question in docs/testing/test-design.md).
pub const RELEASE_MARKER: &str = "plow:retry";

impl PlowWorld {
    /// A task with a pull request that waits for a person: its first code attempt was applied,
    /// and its next attempt ended blocked on content.
    pub async fn waiting_task_with_pull_request(&mut self) {
        self.applied_attempt().await;
        let mut rep = crate::drive::report("blocked");
        rep.block = Some("content".into());
        rep.detail = Some("what does 1.2 mean?".into());
        self.attempt_with("code", &["1.2"], &crate::drive::artifact(None, rep))
            .await;
        let t = self.get_task().await;
        assert_eq!(
            t.field("/state"),
            Some(&json!("waiting_for_person")),
            "the arrangement needs a waiting task; {}",
            t.describe()
        );
    }

    pub fn marker_set_by(&self, actor: Option<&str>) {
        let number = self.var("pull-request");
        self.host.with(|s| {
            let at = s.fresh_id("t");
            if let Some(p) = s.pull_requests.get_mut(&(ids::REPO.to_string(), number)) {
                p.markers.push(plow_memhost::MarkerFact {
                    marker: RELEASE_MARKER.into(),
                    set: true,
                    actor: actor.map(str::to_string),
                    at,
                });
            }
        });
    }

    /// The repository's scheduled CI run on its protected default branch calls the sweep.
    pub async fn scheduled_sweep(&mut self) -> crate::api::Response {
        let (caller, run) = self.team_ci_run(json!({}));
        self.host.with(|s| {
            if let Some(r) = s.runs.get_mut(&run) {
                r.started_how = "schedule".into();
                r.started_by = None;
                r.by_hand = Some(false);
            }
        });
        self.call(
            "POST",
            &format!("/v1/repositories/memory:{}/sweep", ids::REPO),
            Some(json!({})),
            caller,
        )
        .await
    }
}
