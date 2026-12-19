//! PLOW-ARCH-SEALED-CORE. The first two scenarios are about plow's own repository: the required
//! dependency check and CODEOWNERS. They test the quality gate, not the core, so they pass while
//! the core is a stub. The image admission scenario is the platform's deployment, out of scope.

use cucumber::{given, then, when};
use serde_json::json;
use std::path::PathBuf;

use crate::PlowWorld;

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

#[given("a pull request that makes a package of the core import a module of the client")]
async fn core_imports_client(w: &mut PlowWorld) {
    let dir = w.dir.join("fixture-workspace");
    let _ = std::fs::remove_dir_all(&dir);
    for (path, text) in [
        ("Cargo.toml", "[workspace]\nresolver = \"2\"\nmembers = [\"core/plow-core\", \"client/plow-cli\"]\n"),
        ("core/plow-core/Cargo.toml", "[package]\nname = \"plow-core\"\nversion = \"0.0.0\"\nedition = \"2021\"\n\n[dependencies]\nplow-cli = { path = \"../../client/plow-cli\" }\n"),
        ("core/plow-core/src/lib.rs", "pub use plow_cli as client;\n"),
        ("client/plow-cli/Cargo.toml", "[package]\nname = \"plow-cli\"\nversion = \"0.0.0\"\nedition = \"2021\"\n"),
        ("client/plow-cli/src/lib.rs", "pub fn hello() {}\n"),
        ("sealed-core.toml", "core_dir = \"core\"\nplumb_crates = []\nallowed_registries = [\"registry+https://github.com/rust-lang/crates.io-index\"]\n"),
    ] {
        let p = dir.join(path);
        std::fs::create_dir_all(p.parent().unwrap_or(&dir)).expect("fixture directory");
        std::fs::write(p, text).expect("fixture file");
    }
    let lock =
        std::process::Command::new(std::env::var("CARGO").unwrap_or_else(|_| "cargo".into()))
            .args(["generate-lockfile", "--offline"])
            .current_dir(&dir)
            .output()
            .expect("cargo generate-lockfile");
    assert!(
        lock.status.success(),
        "{}",
        String::from_utf8_lossy(&lock.stderr)
    );
    w.vars.insert("fixture".into(), dir.display().to_string());
}

#[when("the plow repository's CI runs on it")]
async fn ci_runs_check(w: &mut PlowWorld) {
    let dir = w.var("fixture");
    let tool = std::env::var("SEALED_CORE_CHECK_BIN")
        .map(PathBuf::from)
        .unwrap_or_else(|_| repo_root().join("target/debug/sealed-core-check"));
    let out = std::process::Command::new(&tool)
        .current_dir(&dir)
        .output()
        .unwrap_or_else(|e| {
            panic!(
                "running {}: {e}; build it with `cargo build -p sealed-core-check`",
                tool.display()
            )
        });
    w.vars.insert(
        "check-status".into(),
        out.status.code().unwrap_or(-1).to_string(),
    );
    w.vars.insert(
        "check-output".into(),
        format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        ),
    );
}

#[then("the import allowlist check fails and names the import")]
async fn check_fails(w: &mut PlowWorld) {
    assert_ne!(
        w.var("check-status"),
        "0",
        "the check passed: {}",
        w.var("check-output")
    );
    let out = w.var("check-output");
    assert!(
        out.contains("`plow-core` depends on `plow-cli`"),
        "the check does not name the import: {out}"
    );
}

#[then("the pull request cannot be merged")]
async fn cannot_merge(_w: &mut PlowWorld) {
    // The check is a job of the quality gate; branch protection must require it, which is a
    // repository setting a maintainer turns on (docs/testing/test-design.md).
    let wf = std::fs::read_to_string(repo_root().join(".github/workflows/quality-gate.yml"))
        .expect("the quality-gate workflow");
    assert!(
        wf.contains("sealed-core:") && wf.contains("sealed-core-check"),
        "the workflow runs no sealed-core check"
    );
}

#[given("a pull request that changes only the release workflow that builds the core image")]
async fn release_workflow_change(w: &mut PlowWorld) {
    w.vars.insert(
        "changed".into(),
        ".github/workflows/release-core.yml".into(),
    );
}

#[when("the pull request asks for review")]
async fn asks_review(_w: &mut PlowWorld) {}

#[then("CODEOWNERS requires the approval of a core maintainer who did not write the change")]
async fn codeowners(w: &mut PlowWorld) {
    let changed = w.var("changed");
    let owners = std::fs::read_to_string(repo_root().join("CODEOWNERS")).expect("CODEOWNERS");
    let owner = owners
        .lines()
        .filter(|l| !l.trim_start().starts_with('#') && !l.trim().is_empty())
        .filter_map(|l| {
            let mut it = l.split_whitespace();
            let pat = it.next()?;
            let who: Vec<&str> = it.collect();
            let pat = pat.trim_start_matches('/');
            (changed.starts_with(pat.trim_end_matches('/')) || changed == pat).then_some(who)
        })
        .next_back();
    let owner = owner.unwrap_or_else(|| panic!("no CODEOWNERS line covers {changed}"));
    assert!(
        owner.iter().any(|o| o.contains("core-maintainers")),
        "{changed} is owned by {owner:?}, not the core maintainers"
    );
}

#[given("an attempt that was never validated")]
async fn never_validated(w: &mut PlowWorld) {
    w.finished_attempt().await;
}

#[when("someone calls requestStepRun for the step `apply` by hand over Hypertext Transfer Protocol (HTTP), without the CLI")]
async fn by_hand_apply(w: &mut PlowWorld) {
    let attempt = w.var("attempt");
    let caller = w.team_ci(json!({}));
    w.call(
        "POST",
        &format!("/v1/attempts/{attempt}/step-runs"),
        Some(json!({ "step": "apply" })),
        caller,
    )
    .await;
}
