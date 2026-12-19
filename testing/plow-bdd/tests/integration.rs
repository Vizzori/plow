//! Runs loam's generated Gherkin for plow against the built core.
//!
//! `cargo build -p plow-core && cargo test -p plow-bdd --test integration`
//!
//! Reports: JUnit XML at `testing/plow-bdd/reports/junit.xml` and Cucumber JSON at
//! `testing/plow-bdd/reports/cucumber.json`, for CI.

use cucumber::{writer, writer::Stats as _, World as _, WriterExt as _};
use plow_bdd::PlowWorld;
use std::fs::File;
use std::path::PathBuf;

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
    let filter = std::env::var("PLOW_SCENARIO").ok();

    let result = PlowWorld::cucumber()
        .max_concurrent_scenarios(4)
        .with_writer(
            writer::Basic::stdout()
                .summarized()
                .tee::<PlowWorld, _>(writer::JUnit::for_tee(junit, 0))
                .tee::<PlowWorld, _>(writer::Json::for_tee(json))
                .normalized(),
        )
        .filter_run(features, move |_, _, sc| match &filter {
            Some(f) => sc.name.contains(f.as_str()),
            None => true,
        })
        .await;
    plow_bdd::postgres::stop();
    if result.execution_has_failed() || result.parsing_errors() > 0 {
        std::process::exit(1);
    }
}
