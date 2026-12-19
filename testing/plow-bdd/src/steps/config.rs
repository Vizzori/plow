//! PLOW-CONFIG-EXPLAIN and the config side of PLOW-CAPABILITIES.

use cucumber::{gherkin::Step, given, then, when};
use serde_json::{json, Value};

use crate::api::Caller;
use crate::family::{self, ids};
use crate::steps::common::rows;
use crate::PlowWorld;

fn values(w: &PlowWorld) -> Vec<Value> {
    w.last()
        .field("/values")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
}

/// The values whose key mentions every word given, case-insensitively.
fn find<'a>(vals: &'a [Value], words: &[&str]) -> Vec<&'a Value> {
    vals.iter()
        .filter(|v| {
            let k = v
                .get("key")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_ascii_lowercase();
            words.iter().all(|w| k.contains(w))
        })
        .collect()
}

fn is_off(v: &Value) -> bool {
    matches!(v.get("value"), Some(Value::Bool(false)))
        || matches!(
            v.get("value").and_then(Value::as_str),
            Some("off") | Some("forbidden") | Some("false")
        )
}

impl PlowWorld {
    /// A new base whose repository profile carries `profile_extra`, at which explainConfig is asked.
    fn rebase_profile(&self, profile_extra: &str) {
        let sha = self.host.with(|s| s.fresh_id("b"));
        let profile = family::profile_yaml(profile_extra);
        self.host.with(|s| {
            s.commit(
                ids::REPO,
                "main",
                &sha,
                &[(".plow/profiles/default.yaml", &profile)],
            )
        });
    }

    async fn explain(&mut self, caller: Caller, sha: Option<&str>) -> crate::api::Response {
        let mut path = format!("/v1/config/explain?repository=memory:{}", ids::REPO);
        if let Some(s) = sha {
            path.push_str(&format!("&sha={s}"));
        }
        self.call("GET", &path, None, caller).await
    }
}

#[given("a company bound for the budget ceiling, a namespace that sets the spec source, and a repository profile that sets the harness")]
async fn layered(_w: &mut PlowWorld) {
    // The standard arrangement: the company sets the daily ceiling and bounds it, the team's
    // namespace sets the spec source, and the repository's profile sets the harness.
}

#[when("a person calls explainConfig for that repository")]
async fn person_explains(w: &mut PlowWorld) {
    let caller = w.person(ids::MEMBER);
    w.explain(caller, None).await;
}

#[then(
    "plow answers 200 with each value and the layer it came from: company, namespace or profile"
)]
async fn each_value_layer(w: &mut PlowWorld) {
    let r = w.last().clone();
    r.assert_status(200);
    let vals = values(w);
    let by_value = |x: &str| {
        vals.iter()
            .find(|v| v.get("value") == Some(&json!(x)))
            .and_then(|v| v.get("layer"))
            .cloned()
    };
    assert_eq!(
        by_value("openspec"),
        Some(json!("namespace")),
        "the spec source does not name the namespace layer; {}",
        r.describe()
    );
    assert_eq!(
        by_value("opencode"),
        Some(json!("profile")),
        "the harness does not name the profile layer; {}",
        r.describe()
    );
    let ceiling = find(&vals, &["ceiling"]);
    assert!(
        ceiling
            .iter()
            .any(|v| v.get("layer") == Some(&json!("company"))),
        "the daily ceiling does not name the company layer; {}",
        r.describe()
    );
}

#[given("a company that does not allow plow merge, and a repository config that turns it on")]
async fn company_forbids_merge(w: &mut PlowWorld) {
    w.company_layer("forbidden", "");
    w.rebase_profile("");
    w.host.with(|s| {
        let sha = s.fresh_id("b");
        s.commit(
            ids::REPO,
            "main",
            &sha,
            &[(
                ".plow/profiles/default.yaml",
                &family::profile_yaml("").replace("merge: off", "merge: on"),
            )],
        );
    });
}

#[then("plow merge shows as off from the company layer, with a note that the repository value lost to the bound")]
async fn merge_off_company(w: &mut PlowWorld) {
    let r = w.last().clone();
    r.assert_status(200);
    let vals = values(w);
    let merge = find(&vals, &["merge"]);
    let v = merge
        .first()
        .unwrap_or_else(|| panic!("no value for plow merge; {}", r.describe()));
    assert!(is_off(v), "plow merge is not off; {v}");
    assert_eq!(
        v.get("layer"),
        Some(&json!("company")),
        "plow merge does not come from the company layer; {v}"
    );
    let note = v.get("note").and_then(Value::as_str).unwrap_or("");
    assert!(
        !note.is_empty(),
        "no note says the repository value lost to the bound; {v}"
    );
}

#[given("a waiver signed by an administrator that loosens a bound for one repository until a date")]
async fn waiver(w: &mut PlowWorld) {
    let extra = format!(
        r#"waivers:
  - id: w-1
    repository: memory:{}
    setting: dailyCeilingMax
    value: 150
    expires: 2099-12-31
    reason: quarter-end migration
    signedBy: memory:u-platform
"#,
        ids::REPO
    );
    w.company_layer("allowed", &extra);
}

#[then("the loosened value shows the waiver layer, its expiry and its reason")]
async fn waiver_layer(w: &mut PlowWorld) {
    let r = w.last().clone();
    r.assert_status(200);
    let vals = values(w);
    assert!(
        vals.iter()
            .any(|v| v.get("layer") == Some(&json!("waiver"))),
        "no value shows the waiver layer; {}",
        r.describe()
    );
    let waivers = r
        .field("/waivers")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let w1 = waivers
        .iter()
        .find(|x| x.get("id") == Some(&json!("w-1")))
        .unwrap_or_else(|| panic!("the waiver is not shown; {}", r.describe()));
    assert_eq!(w1.get("expires"), Some(&json!("2099-12-31")), "{w1}");
    assert_eq!(
        w1.get("reason"),
        Some(&json!("quarter-end migration")),
        "{w1}"
    );
}

#[given("a repository where plow is enabled")]
async fn enabled_repo(_w: &mut PlowWorld) {}

#[when("a caller calls explainConfig in each case below")]
async fn explain_cases(w: &mut PlowWorld, step: &Step) {
    for (name, status, code) in rows(step) {
        let runs = w.core_runs_started();
        let r = match name.as_str() {
            "the call carries no valid token" => w.explain(Caller::Garbage, None).await,
            "the caller cannot read the repository" => {
                let c = w.person(ids::OUTSIDER);
                w.explain(c, None).await
            }
            "the SHA is on an unprotected branch" => {
                w.host.with(|s| s.commit(ids::REPO, "feature/x", "f1", &[]));
                let c = w.person(ids::MEMBER);
                w.explain(c, Some("f1")).await
            }
            other => panic!("unmapped case: {other}"),
        };
        w.case(&name, status, &code, Some(r), runs);
    }
}

#[given("a company and a team that both turn plow merge on, for a repository whose CI has the run proof `read_back`")]
async fn merge_on_read_back(w: &mut PlowWorld) {
    w.company_layer("allowed", "");
    w.host.with(|s| {
        let sha = s.fresh_id("b");
        s.commit(
            ids::REPO,
            "main",
            &sha,
            &[(
                ".plow/profiles/default.yaml",
                &family::profile_yaml("").replace("merge: off", "merge: on"),
            )],
        );
        s.manifest_ci.run_proof = Some(plow_protocol::RunProofKind::ReadBack);
    });
}

#[then("plow merge shows as off from the invariant layer, naming the capability run_proof")]
async fn merge_off_invariant(w: &mut PlowWorld) {
    let r = w.last().clone();
    r.assert_status(200);
    let vals = values(w);
    let merge = find(&vals, &["merge"]);
    let v = merge
        .first()
        .unwrap_or_else(|| panic!("no value for plow merge; {}", r.describe()));
    assert!(is_off(v), "plow merge is not off; {v}");
    assert_eq!(v.get("layer"), Some(&json!("invariant")), "{v}");
    assert_eq!(v.get("capability"), Some(&json!("run_proof")), "{v}");
}
