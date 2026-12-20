//! The required check over the workspace dependency graph (decisions 0003 and 0020): a core
//! crate depends only on core crates, plumb's crates and external crates pinned in Cargo.lock.
//! It fails on any other dependency and names it.
//!
//! It reads two things in `cargo metadata`. What a core crate declares, so that an optional
//! dependency counts too. And what cargo resolved, followed from the core crates to the end: a
//! `[patch]` section or a path override puts another crate under a name that still looks like a
//! registry crate where it is declared.

use anyhow::{bail, ensure, Context, Result};
use serde::Deserialize;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::PathBuf;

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

/// The part of `cargo metadata --format-version 1` the check reads.
#[derive(Deserialize)]
struct Metadata {
    workspace_root: PathBuf,
    packages: Vec<Package>,
    resolve: Option<Resolve>,
}

#[derive(Deserialize)]
struct Package {
    id: String,
    name: String,
    /// `None` for a crate cargo reads from a directory.
    source: Option<String>,
    manifest_path: PathBuf,
    #[serde(default)]
    dependencies: Vec<Declared>,
}

#[derive(Deserialize)]
struct Declared {
    name: String,
    source: Option<String>,
    path: Option<PathBuf>,
}

#[derive(Deserialize)]
struct Resolve {
    nodes: Vec<Node>,
}

#[derive(Deserialize)]
struct Node {
    id: String,
    dependencies: Vec<String>,
}

/// Why a core crate may not depend on this one; `None` when it may. `path` is its directory or
/// manifest, when cargo reads it from one.
fn forbidden(
    name: &str,
    source: Option<&str>,
    path: Option<&PathBuf>,
    core_dir: &PathBuf,
    config: &Config,
) -> Option<String> {
    match (source, path) {
        (None, Some(path)) if path.starts_with(core_dir) => None,
        (None, Some(path)) => Some(format!(
            "a path dependency outside `{}` ({})",
            config.core_dir,
            path.display()
        )),
        (None, None) => Some("a dependency with no source and no path".to_string()),
        (Some(src), _)
            if config.plumb_crates.iter().any(|p| p == name)
                || config.allowed_registries.iter().any(|r| r == src) =>
        {
            None
        }
        (Some(src), _) => Some(format!(
            "a dependency from a source that is not an allowed registry ({src})"
        )),
    }
}

/// Checks `cargo metadata --format-version 1` output against the config. An error means there
/// was nothing to check, which is never a pass.
pub fn check(metadata: &Value, config: &Config) -> Result<Vec<Violation>> {
    let metadata = Metadata::deserialize(metadata).context("reading cargo's metadata")?;
    let core_dir = metadata.workspace_root.join(&config.core_dir);
    let packages: BTreeMap<&str, &Package> = metadata
        .packages
        .iter()
        .map(|p| (p.id.as_str(), p))
        .collect();
    // By its manifest, not by workspace membership: a crate the workspace excludes is core too.
    let core: Vec<&Package> = metadata
        .packages
        .iter()
        .filter(|p| p.source.is_none() && p.manifest_path.starts_with(&core_dir))
        .collect();
    ensure!(
        !core.is_empty(),
        "no crate under `{}`: there is no core to check",
        config.core_dir
    );
    let Some(resolve) = &metadata.resolve else {
        bail!("cargo's metadata has no resolved graph");
    };
    let graph: BTreeMap<&str, &Node> = resolve.nodes.iter().map(|n| (n.id.as_str(), n)).collect();

    let mut violations: Vec<Violation> = Vec::new();
    for p in &core {
        for d in &p.dependencies {
            if let Some(reason) = forbidden(
                &d.name,
                d.source.as_deref(),
                d.path.as_ref(),
                &core_dir,
                config,
            ) {
                violations.push(Violation {
                    core_crate: p.name.clone(),
                    dependency: d.name.clone(),
                    reason,
                });
            }
        }
    }

    // Each crate is visited once, with the names that lead to it from a core crate.
    let mut seen: BTreeSet<&str> = core.iter().map(|p| p.id.as_str()).collect();
    let mut queue: VecDeque<(&str, Vec<&str>)> = core
        .iter()
        .map(|p| (p.id.as_str(), vec![p.name.as_str()]))
        .collect();
    while let Some((id, way)) = queue.pop_front() {
        let node = graph
            .get(id)
            .with_context(|| format!("`{id}` is not in cargo's resolved graph"))?;
        for dep in &node.dependencies {
            if !seen.insert(dep) {
                continue;
            }
            let p = packages
                .get(dep.as_str())
                .with_context(|| format!("`{dep}` is resolved but is no package"))?;
            match forbidden(
                &p.name,
                p.source.as_deref(),
                Some(&p.manifest_path),
                &core_dir,
                config,
            ) {
                None => {
                    let mut way = way.clone();
                    way.push(&p.name);
                    queue.push_back((dep, way));
                }
                Some(reason) => {
                    let named = violations
                        .iter()
                        .any(|v| way == [v.core_crate.as_str()] && v.dependency == p.name);
                    if !named {
                        violations.push(Violation {
                            core_crate: way[0].to_string(),
                            dependency: p.name.clone(),
                            reason: format!("cargo resolves it to {reason}, through {way:?}"),
                        });
                    }
                }
            }
        }
    }
    Ok(violations)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const CRATES_IO: &str = "registry+https://github.com/rust-lang/crates.io-index";

    fn cfg() -> Config {
        Config {
            core_dir: "core".into(),
            plumb_crates: vec!["plumb-checks".into()],
            allowed_registries: vec![CRATES_IO.into()],
        }
    }

    /// A package as cargo resolved it; its id is its name.
    fn package(name: &str, source: Option<&str>, dir: &str) -> Value {
        json!({"id": name, "name": name, "source": source, "manifest_path": format!("{dir}/Cargo.toml"), "dependencies": []})
    }

    /// A workspace of `core-a`, which declares `declared`, and a client; `others` are the other
    /// packages cargo resolved, and `edges` who depends on whom.
    fn meta(declared: Value, others: Vec<Value>, edges: &[(&str, &[&str])]) -> Value {
        let mut core_a = package("core-a", None, "/w/core/a");
        core_a["dependencies"] = declared;
        let mut client = package("client", None, "/w/crates/client");
        client["dependencies"] =
            json!([{"name": "anything", "source": null, "path": "/elsewhere"}]);
        let mut packages = vec![core_a, client];
        packages.extend(others);
        let nodes: Vec<Value> = packages
            .iter()
            .map(|p| {
                let deps = edges
                    .iter()
                    .find(|(from, _)| p["id"] == json!(from))
                    .map(|(_, to)| to.to_vec())
                    .unwrap_or_default();
                json!({"id": p["id"], "dependencies": deps})
            })
            .collect();
        json!({"workspace_root": "/w", "packages": packages, "resolve": {"nodes": nodes}})
    }

    fn violations(m: &Value) -> Vec<Violation> {
        check(m, &cfg()).expect("a core to check")
    }

    #[test]
    fn an_import_from_the_client_fails_and_names_the_import() {
        let m = meta(
            json!([{"name": "client", "source": null, "path": "/w/crates/client", "kind": null}]),
            vec![],
            &[("core-a", &["client"])],
        );
        let v = violations(&m);
        assert_eq!(v.len(), 1, "declared and resolved, and named once: {v:?}");
        assert_eq!(v[0].core_crate, "core-a");
        assert_eq!(v[0].dependency, "client");
        assert!(v[0].to_string().contains("client"));
    }

    #[test]
    fn a_dev_dependency_on_test_infrastructure_fails_too() {
        let m = meta(
            json!([{"name": "plow-memhost", "source": null, "path": "/w/testing/plow-memhost", "kind": "dev"}]),
            vec![],
            &[],
        );
        assert_eq!(violations(&m).len(), 1);
    }

    #[test]
    fn core_crates_plumb_and_registry_crates_pass() {
        let plumb = "git+https://example.invalid/plumb";
        let m = meta(
            json!([
                {"name": "core-b", "source": null, "path": "/w/core/b"},
                {"name": "plumb-checks", "source": plumb},
                {"name": "serde", "source": CRATES_IO}
            ]),
            vec![
                package("core-b", None, "/w/core/b"),
                package("plumb-checks", Some(plumb), "/cargo/git/plumb"),
                package("serde", Some(CRATES_IO), "/cargo/registry/serde"),
            ],
            &[("core-a", &["core-b", "plumb-checks", "serde"])],
        );
        assert_eq!(violations(&m), vec![]);
    }

    #[test]
    fn a_git_dependency_that_is_not_plumb_fails() {
        let m = meta(
            json!([{"name": "evil", "source": "git+https://example.invalid/evil"}]),
            vec![],
            &[],
        );
        assert_eq!(violations(&m).len(), 1);
    }

    #[test]
    fn crates_outside_the_core_are_not_judged() {
        assert_eq!(violations(&meta(json!([]), vec![], &[])), vec![]);
    }

    #[test]
    fn a_registry_crate_that_reaches_the_client_fails_and_shows_the_way() {
        let m = meta(
            json!([{"name": "serde", "source": CRATES_IO}]),
            vec![package("serde", Some(CRATES_IO), "/cargo/registry/serde")],
            &[("core-a", &["serde"]), ("serde", &["client"])],
        );
        let v = violations(&m);
        assert_eq!(v.len(), 1);
        assert_eq!(
            (v[0].core_crate.as_str(), v[0].dependency.as_str()),
            ("core-a", "client")
        );
        assert!(v[0].reason.contains(r#"["core-a", "serde"]"#), "{}", v[0]);
    }

    #[test]
    fn a_crate_of_this_repository_is_not_plumbs_by_its_name() {
        let m = meta(
            json!([{"name": "plumb-checks", "source": null, "path": "/w/crates/plumb-checks"}]),
            vec![],
            &[],
        );
        assert_eq!(violations(&m).len(), 1);
    }

    #[test]
    fn nothing_to_check_is_an_error() {
        let mut no_core = cfg();
        no_core.core_dir = "kernel".into();
        let mut m = meta(json!([]), vec![], &[]);
        assert!(check(&m, &no_core).is_err(), "no crate under core_dir");
        m["resolve"] = Value::Null;
        assert!(check(&m, &cfg()).is_err(), "no resolved graph");
    }
}
