//! `cargo run -p sealed-core-check -- [--config sealed-core.toml]`
//!
//! Runs `cargo metadata --locked --all-features`, so that a dependency not pinned in Cargo.lock
//! fails too and one behind a feature is resolved, and checks the core's dependencies. Exits 1 and
//! names each violation.

use anyhow::{Context, Result};
use std::process::Command;

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let config_path = args
        .windows(2)
        .find(|w| w[0] == "--config")
        .map(|w| w[1].clone())
        .unwrap_or_else(|| "sealed-core.toml".into());
    let config: sealed_core_check::Config = toml::from_str(
        &std::fs::read_to_string(&config_path).with_context(|| format!("reading {config_path}"))?,
    )?;
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
    let out = Command::new(cargo)
        .args([
            "metadata",
            "--format-version",
            "1",
            "--locked",
            "--all-features",
        ])
        .output()
        .context("running cargo metadata")?;
    if !out.status.success() {
        eprintln!("{}", String::from_utf8_lossy(&out.stderr));
        anyhow::bail!("cargo metadata --locked failed: Cargo.lock is missing or not up to date");
    }
    let metadata: serde_json::Value = serde_json::from_slice(&out.stdout)?;
    let violations = sealed_core_check::check(&metadata, &config)?;
    if violations.is_empty() {
        println!("sealed core: every core crate depends only on core crates, plumb's crates and pinned external crates");
        return Ok(());
    }
    for v in &violations {
        eprintln!("sealed core violation: {v}");
    }
    std::process::exit(1);
}
