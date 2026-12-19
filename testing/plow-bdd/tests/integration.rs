//! Runs loam's generated Gherkin for plow against the built core.
//!
//! ```text
//! cargo build -p plow-core -p plow-daemon -p sealed-core-check
//! cargo test -p plow-bdd --test integration
//! PLOW_BATCH=1 cargo test -p plow-bdd --test integration      # one batch of docs/testing/scenario-map.md
//! PLOW_SCENARIO="journal" cargo test -p plow-bdd --test integration
//! ```
//!
//! A scenario with a step no definition matches fails: nothing is skipped quietly.
//! Reports: JUnit XML at `testing/plow-bdd/reports/junit.xml` and Cucumber JSON at
//! `testing/plow-bdd/reports/cucumber.json`, for CI and for `loam verify --results`.

use cucumber::{writer, writer::Stats as _, World as _, WriterExt as _};
use plow_bdd::PlowWorld;
use std::fs::File;
use std::path::PathBuf;

/// The requirements of each batch, as docs/testing/scenario-map.md orders them.
const BATCHES: &[(u8, &[&str])] = &[
    (
        1,
        &[
            "PLOW-ARCH-JOURNAL",
            "PLOW-TASK-STATES",
            "PLOW-ATTEMPT-STATES",
            "PLOW-CONFIG-EXPLAIN",
            "PLOW-CAPABILITIES",
            "PLOW-RUN-PROOF",
            "PLOW-STEP-RUNS",
            "PLOW-CI-CALLERS",
            "PLOW-ARCH-SEALED-CORE",
            "PLOW-ARCH-ADAPTER-CONFORMANCE",
        ],
    ),
    (
        2,
        &[
            "PLOW-ARCH-READ-FROM-BASE",
            "PLOW-INTAKE",
            "PLOW-ATTEMPT",
            "PLOW-BUDGETS",
            "PLOW-NO-PROGRESS",
            "PLOW-PORTS",
            "PLOW-PORT-CODE-HOST",
            "PLOW-PORT-CI",
            "PLOW-PORT-TRACKER",
            "PLOW-ARCH-DRIVER",
        ],
    ),
    (
        3,
        &[
            "PLOW-PROVIDE",
            "PLOW-VALIDATE",
            "PLOW-VERIFY",
            "PLOW-APPLY",
            "PLOW-ARCH-VERDICT-BEFORE-PUSH",
            "PLOW-ARCH-PROTECTED-PATHS",
            "PLOW-ARCH-SINGLE-WRITER",
        ],
    ),
    (
        4,
        &[
            "PLOW-REVIEW",
            "PLOW-MERGE",
            "PLOW-RECONCILE",
            "PLOW-COMMANDS",
            "PLOW-WAITING",
            "PLOW-ARCH-NO-APPROVAL",
            "PLOW-ARCH-RECONCILE",
            "PLOW-ARCH-PLUMB-INTEGRATOR",
        ],
    ),
    (
        5,
        &[
            "PLOW-SWEEP",
            "PLOW-EVENT-INTAKE",
            "PLOW-EVENTS",
            "PLOW-GATE",
            "PLOW-ARCH-GATE",
        ],
    ),
    (6, &["PLOW-STEPS-CLI", "PLOW-CLI-COMMANDS"]),
    (7, &["PLOW-ARCH-NO-KEY-IN-VM"]),
];

/// Scenarios that belong to another batch than their requirement's: the agent image's part of
/// PLOW-ATTEMPT, and the two PLOW-ARCH-DRIVER scenarios that need the daemon.
const MOVED: &[(&str, u8)] = &[
    (
        "The ticket is exchanged before the first dependency is installed",
        7,
    ),
    ("The same task with and without the daemon", 5),
    ("A step run applies with and without the daemon", 5),
    // The verify job's second part, its network and its environment are the CI package's (batch 7).
    ("The patch's code can report nothing and reach nothing", 7),
];

fn requirement_id(description: Option<&str>) -> Option<String> {
    description?.lines().find_map(|l| {
        l.trim()
            .strip_prefix("Requirement-ID:")
            .map(|r| r.trim().to_string())
    })
}

#[tokio::main]
async fn main() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let features = std::env::var("PLOW_FEATURES")
        .map(PathBuf::from)
        .unwrap_or_else(|_| root.join("features"));
    let reports = root.join("reports");
    std::fs::create_dir_all(&reports).expect("creating the reports directory");
    let junit = File::create(reports.join("junit.xml")).expect("junit.xml");
    let json = File::create(reports.join("cucumber.json")).expect("cucumber.json");
    let name_filter = std::env::var("PLOW_SCENARIO").ok();
    let batch: Option<(u8, Vec<&'static str>)> = std::env::var("PLOW_BATCH").ok().map(|b| {
        let n: u8 = b.parse().expect("PLOW_BATCH is a batch number");
        let reqs = BATCHES
            .iter()
            .find(|(k, _)| *k == n)
            .map(|(_, r)| r.to_vec())
            .expect("no such batch");
        (n, reqs)
    });

    let result = PlowWorld::cucumber()
        .max_concurrent_scenarios(4)
        .with_writer(
            writer::Basic::stdout()
                .summarized()
                .tee::<PlowWorld, _>(writer::JUnit::for_tee(junit, 0))
                .tee::<PlowWorld, _>(writer::Json::for_tee(json))
                .normalized(),
        )
        .fail_on_skipped()
        .filter_run(features, move |feature, _, sc| {
            let by_name = name_filter
                .as_ref()
                .map(|f| sc.name.contains(f.as_str()))
                .unwrap_or(true);
            let by_batch = match &batch {
                None => true,
                Some((n, reqs)) => match MOVED.iter().find(|(name, _)| *name == sc.name) {
                    Some((_, b)) => b == n,
                    None => requirement_id(feature.description.as_deref())
                        .map(|r| reqs.contains(&r.as_str()))
                        .unwrap_or(false),
                },
            };
            by_name && by_batch
        })
        .await;
    plow_bdd::postgres::stop();
    if result.execution_has_failed() || result.parsing_errors() > 0 {
        std::process::exit(1);
    }
}
