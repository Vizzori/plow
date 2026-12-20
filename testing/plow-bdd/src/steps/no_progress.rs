//! PLOW-NO-PROGRESS and the stage limits that no CI definition can lift (PLOW-ARCH-DRIVER).

use cucumber::{given, when};
use serde_json::json;

use crate::drive::{artifact, report};
use crate::PlowWorld;

impl PlowWorld {
    /// `n` code attempts of the task, each with a patch of its own.
    pub async fn different_attempts(&mut self, n: usize) {
        for i in 0..n {
            let mut rep = report("patch");
            rep.failing_tests = vec![format!("tests::case_{i}")];
            let art = artifact(
                Some(self.patch(&[("src/thing.rs", &format!("pub fn v{i}() {{}}"))])),
                rep,
            );
            self.attempt_with("code", &["1.1"], &art).await;
        }
    }
}

#[given("a task whose last two code attempts produced the same patch and the same failing tests")]
async fn same_twice(w: &mut PlowWorld) {
    w.take_task().await;
    let mut rep = report("patch");
    rep.failing_tests = vec!["tests::thing".into()];
    let art = artifact(Some(w.patch(&[("src/thing.rs", "pub fn same() {}")])), rep);
    w.attempt_with("code", &["1.1"], &art).await;
    w.attempt_with("code", &["1.1"], &art).await;
}

#[given("a profile that keeps the default of three attempts per stage, and a task that already made three code attempts")]
async fn three_made(w: &mut PlowWorld) {
    w.take_task().await;
    w.different_attempts(3).await;
}

#[when(regex = r"^the driver calls createAttempt with the kind code$")]
async fn create_code(w: &mut PlowWorld) {
    w.create_attempt("code", &["1.1"], json!({})).await;
}

#[given("a profile that keeps the default of two rounds that fix a failed CI run, and a task that used both")]
async fn two_fix_rounds(w: &mut PlowWorld) {
    for i in 0..2 {
        let run = w.failed_pull_request_run().await;
        let r = w
            .create_attempt(
                "code",
                &["1.1"],
                json!({ "reason": "fix_ci", "ciRun": format!("memory:{run}") }),
            )
            .await;
        assert_eq!(
            r.status,
            201,
            "the arrangement needs fix round {}; {}",
            i + 1,
            r.describe()
        );
        let attempt = r.str_field("/id");
        let (inputs, _) = w.receive_inputs(&attempt).await;
        assert_eq!(inputs.status, 200, "{}", inputs.describe());
        let run_facts = w.core_run(&attempt, "attempt").await;
        w.finish_attempt_run(
            &run_facts.id,
            &artifact(
                Some(w.patch(&[("src/thing.rs", &format!("pub fn fix{i}() {{}}"))])),
                report("patch"),
            ),
        );
        w.get_attempt(&attempt).await;
    }
}

#[when("the CI run of its pull request fails again and the driver calls createAttempt with the reason fix_ci")]
async fn third_fix(w: &mut PlowWorld) {
    let run = w.failed_pull_request_run().await;
    w.create_attempt(
        "code",
        &["1.1"],
        json!({ "reason": "fix_ci", "ciRun": format!("memory:{run}") }),
    )
    .await;
}

#[given("a task whose last code attempt produced a patch different from the one before it")]
async fn different_last(w: &mut PlowWorld) {
    w.take_task().await;
    w.different_attempts(2).await;
}

#[given("a team's CI definition that loops the code attempt step five times")]
async fn loops_five(w: &mut PlowWorld) {
    w.take_task().await;
}

#[given("a profile that allows three attempts per stage")]
async fn three_per_stage(w: &mut PlowWorld) {
    // The standard profile keeps the default of three; the loop's first three attempts run.
    w.different_attempts(3).await;
}

#[when("the fourth attempt step runs")]
async fn fourth_step(w: &mut PlowWorld) {
    w.create_attempt("code", &["1.1"], json!({})).await;
}
