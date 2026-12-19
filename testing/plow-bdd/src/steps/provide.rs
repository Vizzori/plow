//! PLOW-PROVIDE: a person can bring the artifact of any stage.

use cucumber::{gherkin::Step, given, then, when};
use plow_ports::code_host::PullRequestState;
use plow_ports::{ActorKind, PermissionLevel};
use serde_json::{json, Value};

use crate::api::{Caller, Response};
use crate::drive::sha256_hex;
use crate::family::{self, ids};
use crate::steps::common::rows;
use crate::PlowWorld;

/// A person who opens their own pull requests in the target repository.
pub const DEV: &str = "u-dev";

impl PlowWorld {
    pub async fn provide(&mut self, caller: Caller, body: Value) -> Response {
        let task = self.var("task");
        self.call(
            "POST",
            &format!("/v1/tasks/{task}/artifacts"),
            Some(body),
            caller,
        )
        .await
    }

    /// A pull request a person opened in the target repository from a branch of their own, with
    /// a change to `path`, and who pushed each commit (or `None` where the host cannot tell).
    pub fn person_pull_request(
        &self,
        author: &str,
        path: &str,
        content: &str,
        pushers: Option<Vec<String>>,
    ) -> String {
        self.host.with(|s| {
            s.actor(author, Some(ActorKind::Person));
            s.grant(ids::REPO, author, Some(PermissionLevel::Write));
            let branch = format!("{author}/work-{}", s.next_id);
            let sha = s.fresh_id("c");
            s.commit(ids::REPO, &branch, &sha, &[(path, content)]);
            let r = s.repos.get_mut(ids::REPO).expect("the repository");
            let number = r.next_pr.to_string();
            r.next_pr += 1;
            let base = r
                .branches
                .get("main")
                .map(|b| b.head.clone())
                .unwrap_or_default();
            s.pull_requests.insert(
                (ids::REPO.into(), number.clone()),
                plow_memhost::PullRequestFacts {
                    repo: ids::REPO.into(),
                    number: number.clone(),
                    head: sha,
                    base,
                    base_branch: "main".into(),
                    head_branch: branch,
                    head_repo: ids::REPO.into(),
                    state: PullRequestState::Open,
                    draft: false,
                    author: author.into(),
                    pushers,
                    approvals: vec![],
                    body: String::new(),
                    title: format!("{author}'s change"),
                    merged_by: None,
                    merged_head: None,
                    base_head_before: None,
                    threads: vec![],
                    markers: vec![],
                    statuses: vec![],
                    checks_state: "success".into(),
                    check_runs: vec![],
                    reverts: None,
                },
            );
            number
        })
    }

    /// The state of a unit of the task, as getTask gives it.
    pub async fn unit_state(&mut self, unit: &str) -> String {
        let t = self.get_task().await;
        t.field("/units")
            .and_then(Value::as_array)
            .and_then(|u| {
                u.iter()
                    .find(|x| {
                        x.get("id") == Some(&json!(unit)) || x.get("number") == Some(&json!(unit))
                    })
                    .cloned()
            })
            .and_then(|u| u.get("state").and_then(Value::as_str).map(str::to_string))
            .unwrap_or_else(|| panic!("the task has no unit {unit}; {}", t.describe()))
    }
}

#[given("a task from an issue whose profile gives the plan stage to a person")]
async fn plan_to_person(w: &mut PlowWorld) {
    w.issue_task(
        &family::profile_yaml("personStages: [plan]\n"),
        ids::REQUESTER,
    )
    .await;
}

#[when("the person runs `plow provide` with a plan file, which calls provideArtifact with the stage plan")]
async fn person_provides_plan(w: &mut PlowWorld) {
    // The steps CLI is batch 6's; here the call it makes.
    let plan = "PLAN-7: first add the type, then the function, then its tests\n";
    w.vars
        .insert("plan-hash".into(), sha256_hex(plan.as_bytes()));
    let caller = w.person(ids::MEMBER);
    w.provide(
        caller,
        json!({ "stage": "plan", "units": ["1", "2"], "content": plan }),
    )
    .await;
}

#[then("plow answers 201 with an attempt of kind plan, provenance human and the plan's hash")]
async fn plan_attempt(w: &mut PlowWorld) {
    let r = w.last().clone();
    r.assert_status(201);
    assert_eq!(r.field("/kind"), Some(&json!("plan")), "{}", r.describe());
    assert_eq!(
        r.field("/provenance"),
        Some(&json!("human")),
        "{}",
        r.describe()
    );
    // The contract does not say which field of the attempt holds a plan's hash, so any string
    // of the answer may; it must be the SHA-256 of the plan the person brought.
    let hash = w.var("plan-hash");
    let mut strings = Vec::new();
    collect_strings(&r.body, &mut strings);
    assert!(
        strings
            .iter()
            .any(|s| s.trim_start_matches("sha256:") == hash),
        "the attempt does not carry the plan's hash {hash}; {}",
        r.describe()
    );
}

#[then("the next attempt of the task receives that plan among its inputs")]
async fn next_gets_plan(w: &mut PlowWorld) {
    let r = w.create_attempt("code", &["1"], json!({})).await;
    assert_eq!(
        r.status,
        201,
        "the next attempt was not started; {}",
        r.describe()
    );
    let attempt = r.str_field("/id");
    let (inputs, ticket) = w.receive_inputs(&attempt).await;
    assert_eq!(inputs.status, 200, "{}", inputs.describe());
    let plan = inputs
        .field("/plan")
        .cloned()
        .unwrap_or_else(|| panic!("the inputs hold no plan; {}", inputs.describe()));
    let text = w.download_input(&plan, &ticket).await;
    assert!(
        text.contains("PLAN-7"),
        "the inputs' plan is not the one the person brought"
    );
}

#[given("a tests file whose header says it was written by an agent")]
async fn agent_header(w: &mut PlowWorld) {
    w.take_task().await;
    let content = w.patch(&[(
        "tests/thing_test.rs",
        "// provenance: agent\n// written-by: opencode\n#[test]\nfn thing() {}\n",
    )]);
    w.vars.insert("tests-patch".into(), content);
}

#[when("a person provides it for the tests stage")]
async fn person_provides_tests(w: &mut PlowWorld) {
    let content = w.var("tests-patch");
    let caller = w.person(ids::MEMBER);
    w.provide(
        caller,
        json!({ "stage": "tests", "units": ["1.1"], "content": content }),
    )
    .await;
}

#[then("the recorded attempt has the provenance human")]
async fn provenance_human(w: &mut PlowWorld) {
    let r = w.last().clone();
    r.assert_status(201);
    let attempt = r.str_field("/id");
    let a = w.get_attempt(&attempt).await;
    assert_eq!(
        a.field("/provenance"),
        Some(&json!("human")),
        "{}",
        a.describe()
    );
}

#[given("a unit assigned to a person who opened a pull request for it")]
async fn unit_to_person(w: &mut PlowWorld) {
    w.new_base_profile(&family::profile_yaml(&format!(
        "personUnits: {{\"1.1\": memory:{DEV}}}\n"
    )));
    w.take_task().await;
    let t = w.get_task().await;
    let assignee = t.field("/units").and_then(Value::as_array).and_then(|u| {
        u.iter()
            .find(|x| x.get("id") == Some(&json!("1.1")) || x.get("number") == Some(&json!("1.1")))
            .and_then(|x| x.get("assignee").cloned())
    });
    assert_eq!(
        assignee,
        Some(json!("person")),
        "the arrangement needs unit 1.1 assigned to a person (profile key personUnits); {}",
        t.describe()
    );
    let number = w.person_pull_request(
        DEV,
        "src/thing.rs",
        "pub fn by_hand() {}\n",
        Some(vec![DEV.into()]),
    );
    w.vars.insert("person-pr".into(), number);
}

#[when("the driver calls provideArtifact with that pull request for the code stage")]
async fn driver_provides_pr(w: &mut PlowWorld) {
    let number = w.var("person-pr");
    let caller = w.team_ci(json!({}));
    w.provide(
        caller,
        json!({ "stage": "code", "units": ["1.1"], "pullRequest": number }),
    )
    .await;
}

#[then(regex = r"^plow answers 201 with (?:a new|an) attempt of provenance human$")]
async fn human_attempt(w: &mut PlowWorld) {
    let r = w.last().clone();
    r.assert_status(201);
    assert_eq!(
        r.field("/provenance"),
        Some(&json!("human")),
        "{}",
        r.describe()
    );
    let id = r.str_field("/id");
    assert_ne!(
        Some(&id),
        w.vars.get("first-human-attempt"),
        "the same attempt came back"
    );
    w.vars.insert("attempt".into(), id);
}

#[then("the unit is not done until that attempt passes the validate and verify steps")]
async fn not_done_until(w: &mut PlowWorld) {
    let attempt = w.var("attempt");
    let a = w.get_attempt(&attempt).await;
    assert!(
        a.field("/verdict").is_none(),
        "an earlier verdict counts for the new attempt; {}",
        a.describe()
    );
    assert!(
        matches!(
            a.field("/verification").and_then(Value::as_str),
            None | Some("not_run")
        ),
        "an earlier verify result counts for the new attempt; {}",
        a.describe()
    );
    assert_ne!(
        w.unit_state("1.1").await,
        "done",
        "the unit is done before its attempt was validated"
    );
    let v = w.run_step(&attempt, "validate").await;
    assert_eq!(
        v.status,
        200,
        "the person's artifact did not pass the validate step; {}",
        v.describe()
    );
    assert_ne!(
        w.unit_state("1.1").await,
        "done",
        "the unit is done before its attempt passed verify"
    );
    // The same steps as an agent's: the bot-applier pushes the frozen patch to the task's
    // agent branch and opens the task's own pull request, and verify runs on it.
    let a = w.run_step(&attempt, "apply").await;
    assert_eq!(
        a.status,
        200,
        "the person's artifact did not pass the apply step; {}",
        a.describe()
    );
    let task_pr = a.str_field("/pullRequest");
    w.vars.insert("pull-request".into(), task_pr.clone());
    if let Some(person_pr) = w.vars.get("person-pr").cloned() {
        assert_ne!(
            task_pr, person_pr,
            "the bot-applier did not open the task's own pull request"
        );
        let (task_branch, person_branch) = w.host.with(|s| {
            (
                s.pr(ids::REPO, &task_pr).map(|p| p.head_branch.clone()),
                s.pr(ids::REPO, &person_pr).map(|p| p.head_branch.clone()),
            )
        });
        assert_ne!(
            task_branch, person_branch,
            "the frozen patch went to the person's branch, not the task's agent branch"
        );
    }
    let verified = w.verify_with(&attempt, "passed").await;
    assert_eq!(
        verified.field("/verification"),
        Some(&json!("passed")),
        "the person's artifact did not pass the verify step; {}",
        verified.describe()
    );
}

/// Every string in a JSON value, at any depth.
fn collect_strings(v: &Value, out: &mut Vec<String>) {
    match v {
        Value::String(s) => out.push(s.clone()),
        Value::Array(a) => a.iter().for_each(|x| collect_strings(x, out)),
        Value::Object(o) => o.values().for_each(|x| collect_strings(x, out)),
        _ => {}
    }
}

#[then("the task's `requestedBy` now names that person too, so their approval of the pull request does not count")]
async fn requested_by_dev(w: &mut PlowWorld) {
    let t = w.get_task().await;
    let by: Vec<String> = t
        .field("/requestedBy")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    assert!(
        by.iter().any(|a| a == DEV || a == &format!("memory:{DEV}")),
        "requestedBy does not name {DEV}; {}",
        t.describe()
    );
    assert!(
        by.iter().any(|a| a.ends_with(ids::MEMBER)),
        "requestedBy lost the first requester; {}",
        t.describe()
    );
}

#[given("a unit whose code a person provided, and whose verify run ended with the outcome failed")]
async fn provided_code_failed(w: &mut PlowWorld) {
    w.take_task().await;
    let content = w.patch(&[("src/thing.rs", "pub fn by_hand() { broken() }")]);
    let caller = w.person(ids::MEMBER);
    let r = w
        .provide(
            caller,
            json!({ "stage": "code", "units": ["1.1"], "content": content }),
        )
        .await;
    assert_eq!(
        r.status,
        201,
        "the arrangement needs code a person brought; {}",
        r.describe()
    );
    let attempt = r.str_field("/id");
    w.vars.insert("first-human-attempt".into(), attempt.clone());
    w.run_step(&attempt, "validate").await.assert_status(200);
    let a = w.run_step(&attempt, "apply").await;
    a.assert_status(200);
    let v = w.verify_with(&attempt, "failed").await;
    assert_eq!(
        v.field("/verification"),
        Some(&json!("failed")),
        "{}",
        v.describe()
    );
}

#[when("the person calls provideArtifact with a corrected version for that unit")]
async fn corrected(w: &mut PlowWorld) {
    let content = w.patch(&[("src/thing.rs", "pub fn by_hand() {}")]);
    let caller = w.person(ids::MEMBER);
    w.provide(
        caller,
        json!({ "stage": "code", "units": ["1.1"], "content": content }),
    )
    .await;
}

#[when("a caller calls provideArtifact in each case below")]
async fn provide_cases(w: &mut PlowWorld, step: &Step) {
    for (name, status, code) in rows(step) {
        w.new_base("");
        let (caller, body) = match name.as_str() {
            "the call carries no valid token" => {
                w.take_task().await;
                (Caller::Garbage, json!({ "stage": "code", "units": ["1.1"], "content": w.patch(&[("src/a.rs", "a")]) }))
            }
            "the person has no right to start or steer the task" => {
                w.take_task().await;
                (w.person(ids::OUTSIDER), json!({ "stage": "code", "units": ["1.1"], "content": w.patch(&[("src/a.rs", "a")]) }))
            }
            "the caller presents no person's token, and gives the artifact as content or names a pull request whose author the code host does not report as a person" => {
                // Two calls, both refused alike: content from the team's CI, and the team's CI
                // naming a pull request a bot opened. The row keeps the first that is not.
                w.take_task().await;
                let n = w.person_pull_request(BOT_AUTHOR, "src/a.rs", "a", Some(vec![BOT_AUTHOR.into()]));
                w.host.with(|s| s.actor(BOT_AUTHOR, Some(ActorKind::Bot)));
                let before = w.mark();
                let attempts = w.attempts_recorded().await;
                let content = json!({ "stage": "code", "units": ["1.1"], "content": w.patch(&[("src/a.rs", "a")]) });
                let first = w.provide(w.team_ci(json!({})), content).await;
                let second = w.provide(w.team_ci(json!({})), json!({ "stage": "code", "units": ["1.1"], "pullRequest": n })).await;
                let r = [first, second]
                    .into_iter()
                    .find(|x| !(x.status == status && x.code() == Some(code.as_str())))
                    .unwrap_or_else(|| w.last().clone());
                w.case(&name, status, &code, Some(r), before);
                w.attempts_left_behind(attempts).await;
                w.vars.remove("base");
                continue;
            }
            "the code host does not show who pushed each commit of the pull request it names" => {
                w.take_task().await;
                let n = w.person_pull_request(DEV, "src/a.rs", "a", None);
                (w.team_ci(json!({})), json!({ "stage": "code", "units": ["1.1"], "pullRequest": n }))
            }
            "the profile turned the stage off" => {
                w.new_base_profile(&family::profile_yaml("").replace("stages: [plan, tests, code]", "stages: [tests, code]"));
                w.take_task().await;
                (w.person(ids::MEMBER), json!({ "stage": "plan", "units": ["1.1"], "content": "a plan" }))
            }
            "a unit the artifact names already has a validated artifact of that stage; a code artifact whose verify failed, or whose last two verify runs ended without a result, does not count" => {
                let a = w.finished_attempt().await;
                let v = w.run_step(&a, "validate").await;
                assert_eq!(v.status, 200, "the row needs a validated code artifact; {}", v.describe());
                (w.person(ids::MEMBER), json!({ "stage": "code", "units": ["1.1"], "content": w.patch(&[("src/a.rs", "a")]) }))
            }
            "the pull request it names is already merged" => {
                w.take_task().await;
                let n = w.person_pull_request(DEV, "src/a.rs", "a", Some(vec![DEV.into()]));
                w.host.with(|s| {
                    if let Some(p) = s.pull_requests.get_mut(&(ids::REPO.to_string(), n.clone())) {
                        p.state = PullRequestState::Merged;
                        p.merged_by = Some(ids::LEAD.into());
                        p.merged_head = Some(p.head.clone());
                    }
                });
                (w.team_ci(json!({})), json!({ "stage": "code", "units": ["1.1"], "pullRequest": n }))
            }
            other => panic!("unmapped case: {other}"),
        };
        let before = w.mark();
        let attempts = w.attempts_recorded().await;
        let r = w.provide(caller, body).await;
        w.case(&name, status, &code, Some(r), before);
        w.attempts_left_behind(attempts).await;
        w.vars.remove("base");
    }
}

/// An account the code host reports as a bot, which opens pull requests.
const BOT_AUTHOR: &str = "ci-helper-bot";

impl PlowWorld {
    /// Notes on the last row an attempt the task now records beyond `before`.
    async fn attempts_left_behind(&mut self, before: usize) {
        let now = self.attempts_recorded().await;
        if now != before {
            self.case_effect(
                "attempt",
                format!("the task records {now} attempts, {before} before the call"),
            );
        }
    }
}
