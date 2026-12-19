//! The required check over the workspace dependency graph (decisions 0003 and 0020): a core
//! crate depends only on core crates, plumb's crates and external crates pinned in Cargo.lock.
//! It fails on any other dependency and names it.

use serde::Deserialize;
use serde_json::Value;
use std::path::{Path, PathBuf};

#[derive(Debug, Deserialize)]
pub struct Config {
    pub core_dir: String,
    #[serde(default)]
    pub plumb_crates: Vec<String>,
    #[serde(default)]
    pub allowed_registries: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Violation {
    pub core_crate: String,
    pub dependency: String,
    pub reason: String,
}

impl std::fmt::Display for Violation {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "core crate `{}` depends on `{}`: {}",
            self.core_crate, self.dependency, self.reason
        )
    }
}

fn under(path: &Path, dir: &Path) -> bool {
    path.starts_with(dir)
}

/// Checks `cargo metadata --format-version 1` output against the config.
pub fn check(metadata: &Value, config: &Config) -> Vec<Violation> {
    let root = PathBuf::from(
        metadata
            .get("workspace_root")
            .and_then(Value::as_str)
            .unwrap_or_default(),
    );
    let core_dir = root.join(&config.core_dir);
    let members: Vec<&str> = metadata
        .get("workspace_members")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    let packages = metadata
        .get("packages")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let mut violations = Vec::new();
    for p in &packages {
        let id = p.get("id").and_then(Value::as_str).unwrap_or_default();
        if !members.contains(&id) {
            continue;
        }
        let manifest = PathBuf::from(
            p.get("manifest_path")
                .and_then(Value::as_str)
                .unwrap_or_default(),
        );
        if !under(&manifest, &core_dir) {
            continue;
        }
        let name = p
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        for d in p
            .get("dependencies")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default()
        {
            let dep = d
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            if config.plumb_crates.contains(&dep) {
                continue;
            }
            let source = d.get("source").and_then(Value::as_str);
            let path = d.get("path").and_then(Value::as_str).map(PathBuf::from);
            let reason = match (source, path) {
                (_, Some(path)) => {
                    if under(&path, &core_dir) {
                        continue;
                    }
                    format!(
                        "a path dependency outside `{}` ({})",
                        config.core_dir,
                        path.display()
                    )
                }
                (Some(src), None) => {
                    if config.allowed_registries.iter().any(|r| r == src) {
                        continue;
                    }
                    format!("a dependency from a source that is not an allowed registry ({src})")
                }
                (None, None) => "a dependency with no source and no path".to_string(),
            };
            violations.push(Violation {
                core_crate: name.clone(),
                dependency: dep,
                reason,
            });
        }
    }
    violations
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn cfg() -> Config {
        Config {
            core_dir: "core".into(),
            plumb_crates: vec!["plumb-checks".into()],
            allowed_registries: vec!["registry+https://github.com/rust-lang/crates.io-index".into()],
        }
    }

    fn meta(deps: Value) -> Value {
        json!({
            "workspace_root": "/w",
            "workspace_members": ["core-a 0.0.0 (path+file:///w/core/a)", "client 0.0.0 (path+file:///w/crates/client)"],
            "packages": [
                {"id": "core-a 0.0.0 (path+file:///w/core/a)", "name": "core-a", "manifest_path": "/w/core/a/Cargo.toml", "dependencies": deps},
                {"id": "client 0.0.0 (path+file:///w/crates/client)", "name": "client", "manifest_path": "/w/crates/client/Cargo.toml",
                 "dependencies": [{"name": "anything", "source": null, "path": "/elsewhere"}]}
            ]
        })
    }

    #[test]
    fn an_import_from_the_client_fails_and_names_the_import() {
        let m = meta(
            json!([{"name": "client", "source": null, "path": "/w/crates/client", "kind": null}]),
        );
        let v = check(&m, &cfg());
        assert_eq!(v.len(), 1);
        assert_eq!(v[0].core_crate, "core-a");
        assert_eq!(v[0].dependency, "client");
        assert!(v[0].to_string().contains("client"));
    }

    #[test]
    fn a_dev_dependency_on_test_infrastructure_fails_too() {
        let m = meta(
            json!([{"name": "plow-memhost", "source": null, "path": "/w/testing/plow-memhost", "kind": "dev"}]),
        );
        assert_eq!(check(&m, &cfg()).len(), 1);
    }

    #[test]
    fn core_crates_plumb_and_registry_crates_pass() {
        let m = meta(json!([
            {"name": "core-b", "source": null, "path": "/w/core/b"},
            {"name": "plumb-checks", "source": "git+https://example.invalid/plumb"},
            {"name": "serde", "source": "registry+https://github.com/rust-lang/crates.io-index"}
        ]));
        assert!(check(&m, &cfg()).is_empty());
    }

    #[test]
    fn a_git_dependency_that_is_not_plumb_fails() {
        let m = meta(json!([{"name": "evil", "source": "git+https://example.invalid/evil"}]));
        assert_eq!(check(&m, &cfg()).len(), 1);
    }

    #[test]
    fn crates_outside_the_core_are_not_judged() {
        let m = meta(json!([]));
        assert!(check(&m, &cfg()).is_empty());
    }
}
