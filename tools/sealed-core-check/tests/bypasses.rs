//! Runs the built check, with the real cargo, over small workspaces that once got a forbidden
//! dependency past it. Each works offline: the only registry crate is replaced by a patch.

use std::path::PathBuf;
use std::process::Command;

const WORKSPACE: &str = "[workspace]\nresolver = \"2\"\nmembers = [\"core/a\"]\n";
const CONFIG: &str = "core_dir = \"core\"\nallowed_registries = [\"registry+https://github.com/rust-lang/crates.io-index\"]\n";
const PATCH: &str = "[patch.crates-io]\nplow-test-dependency = { path = \"client/evil\" }\n";

fn package(name: &str, dependencies: &str) -> String {
    format!("[package]\nname = \"{name}\"\nversion = \"1.0.0\"\nedition = \"2021\"\n\n[dependencies]\n{dependencies}\n")
}

/// Writes the workspace, locks it and runs the check in it: whether it passed, and its output.
fn check(name: &str, files: &[(&str, &str)]) -> (bool, String) {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = std::fs::remove_dir_all(&dir);
    for (path, text) in files {
        let path = dir.join(path);
        let parent = path.parent().expect("a parent directory");
        std::fs::create_dir_all(parent).expect("the fixture's directory");
        std::fs::write(&path, text).expect("the fixture's file");
        if text.contains("[package]") {
            std::fs::create_dir_all(parent.join("src")).expect("src");
            std::fs::write(parent.join("src/lib.rs"), "").expect("lib.rs");
        }
    }
    let lock = Command::new(env!("CARGO"))
        .args(["generate-lockfile", "--offline"])
        .current_dir(&dir)
        .output()
        .expect("cargo generate-lockfile");
    assert!(
        lock.status.success(),
        "{}",
        String::from_utf8_lossy(&lock.stderr)
    );
    let out = Command::new(env!("CARGO_BIN_EXE_sealed-core-check"))
        .current_dir(&dir)
        .output()
        .expect("the check");
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    (out.status.success(), text)
}

#[test]
fn a_core_of_core_crates_passes() {
    let (passed, out) = check(
        "clean",
        &[
            ("Cargo.toml", WORKSPACE),
            ("sealed-core.toml", CONFIG),
            (
                "core/a/Cargo.toml",
                &package("a", "b = { path = \"../b\" }"),
            ),
            ("core/b/Cargo.toml", &package("b", "")),
        ],
    );
    assert!(passed, "{out}");
}

#[test]
fn a_patch_of_a_registry_crate_fails() {
    for (name, manifest, cargo_config) in [
        ("patch-in-manifest", format!("{WORKSPACE}\n{PATCH}"), ""),
        ("patch-in-cargo-config", WORKSPACE.to_string(), PATCH),
    ] {
        let (passed, out) = check(
            name,
            &[
                ("Cargo.toml", &manifest),
                (".cargo/config.toml", cargo_config),
                ("sealed-core.toml", CONFIG),
                (
                    "core/a/Cargo.toml",
                    &package("a", "plow-test-dependency = \"1\""),
                ),
                (
                    "client/evil/Cargo.toml",
                    &package("plow-test-dependency", ""),
                ),
            ],
        );
        assert!(!passed, "{name}: {out}");
        assert!(
            out.contains("core crate `a` depends on `plow-test-dependency`"),
            "{name}: {out}"
        );
    }
}

#[test]
fn an_excluded_crate_under_the_core_is_judged() {
    let (passed, out) = check(
        "excluded",
        &[
            (
                "Cargo.toml",
                &format!("{WORKSPACE}exclude = [\"core/b\"]\n"),
            ),
            ("sealed-core.toml", CONFIG),
            (
                "core/a/Cargo.toml",
                &package("a", "b = { path = \"../b\" }"),
            ),
            (
                "core/b/Cargo.toml",
                &package("b", "fakes = { path = \"../../testing/fakes\" }"),
            ),
            ("testing/fakes/Cargo.toml", &package("fakes", "")),
        ],
    );
    assert!(!passed, "{out}");
    assert!(out.contains("core crate `b` depends on `fakes`"), "{out}");
}

#[test]
fn a_core_directory_that_is_not_there_fails() {
    let (passed, out) = check(
        "no-core",
        &[
            ("Cargo.toml", WORKSPACE),
            ("sealed-core.toml", "core_dir = \"kernel\"\n"),
            ("core/a/Cargo.toml", &package("a", "")),
        ],
    );
    assert!(!passed, "{out}");
    assert!(out.contains("no crate under `kernel`"), "{out}");
}
