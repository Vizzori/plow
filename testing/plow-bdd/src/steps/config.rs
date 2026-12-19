//! PLOW-CONFIG-EXPLAIN and the config side of PLOW-CAPABILITIES.
//!
//! A `ConfigValue.key` is the setting's path in the provisional `plow/config v0` schema
//! (docs/testing/config-schema-v0.md): `merge`, `harness`, `specSource`, `budget.dailyCeiling`.

use cucumber::{gherkin::Step, given, then, when};
use serde_json::{json, Value};

use crate::api::Caller;
use crate::family::{self, ids};
use crate::steps::common::rows;
use crate::PlowWorld;

fn value(w: &PlowWorld, key: &str) -> Value {
    let r = w.last();
    r.field("/values")
        .and_then(Value::as_array)
        .and_then(|vals| {
            vals.iter()
                .find(|v| v.get("key") == Some(&json!(key)))
                .cloned()
        })
        .unwrap_or_else(|| {
            panic!(
                "the explanation has no value with the key {key}; {}",
                r.describe()
            )
        })
}

fn is_off(v: &Value) -> bool {
    matches!(v.get("value"), Some(Value::Bool(false))) || v.get("value") == Some(&json!("off"))
}

impl PlowWorld {
    async fn explain(&mut self, caller: Caller, sha: Option<&str>) -> crate::api::Response {
        let mut path = format!("/v1/config/explain?repository=memory:{}", ids::REPO);
        if let Some(s) = sha {
            path.push_str(&format!("&sha={s}"));
        }
        self.call("GET", &path, None, caller).await
    }

    /// Commits a profile to the protected default branch, which explainConfig reads at its head.
    fn head_profile(&self, profile: &str) {
        self.host.with(|s| {
            let sha = s.fresh_id("b");
            s.commit(
                ids::REPO,
                "main",
                &sha,
                &[(".plow/profiles/default.yaml", profile)],
            );
        });
    }
}

#[given("a company bound for the budget ceiling, a namespace that sets the spec source, and a repository profile that sets the harness")]
async fn layered(_w: &mut PlowWorld) {
    // The standard arrangement: the company sets the team's daily ceiling and bounds it, the
    // team's namespace sets the spec source, and the repository's profile sets the harness.
}

#[when("a person calls explainConfig for that repository")]
async fn person_explains(w: &mut PlowWorld) {
    // Kept for "the journal is unchanged by the read" (test-design.md, question 17).
    w.remember_journal().await;
    let caller = w.person(ids::MEMBER);
    w.explain(caller, None).await;
}

#[then(
    "plow answers 200 with each value and the layer it came from: company, namespace or profile"
)]
async fn each_value_layer(w: &mut PlowWorld) {
    w.last().clone().assert_status(200);
    let spec = value(w, "specSource");
    assert_eq!(
        (spec.get("value"), spec.get("layer")),
        (Some(&json!("openspec")), Some(&json!("namespace"))),
        "{spec}"
    );
    let harness = value(w, "harness");
    assert_eq!(
        (harness.get("value"), harness.get("layer")),
        (Some(&json!("opencode")), Some(&json!("profile"))),
        "{harness}"
    );
    let ceiling = value(w, "budget.dailyCeiling");
    assert_eq!(
        (ceiling.get("value"), ceiling.get("layer")),
        (Some(&json!(100)), Some(&json!("company"))),
        "{ceiling}"
    );
    assert_eq!(
        ceiling.get("bound"),
        Some(&json!(100)),
        "the company's bound is not shown; {ceiling}"
    );
}

#[given("a company that does not allow plow merge, and a repository config that turns it on")]
async fn company_forbids_merge(w: &mut PlowWorld) {
    w.company_layer("forbidden", "");
    w.head_profile(&family::profile_yaml("").replace("merge: off", "merge: on"));
}

#[then("plow merge shows as off from the company layer, with a note that the repository value lost to the bound")]
async fn merge_off_company(w: &mut PlowWorld) {
    w.last().clone().assert_status(200);
    let v = value(w, "merge");
    assert!(is_off(&v), "plow merge is not off; {v}");
    assert_eq!(
        v.get("layer"),
        Some(&json!("company")),
        "plow merge does not come from the company layer; {v}"
    );
    assert_eq!(
        v.get("bound"),
        Some(&json!("forbidden")),
        "the company's bound is not shown; {v}"
    );
    let note = v.get("note").and_then(Value::as_str).unwrap_or("");
    assert!(
        !note.is_empty(),
        "no note says that the repository's value lost to the bound; {v}"
    );
}

#[given("a waiver signed by an administrator that loosens a bound for one repository until a date")]
async fn waiver(w: &mut PlowWorld) {
    let extra = format!(
        r#"waivers:
  - id: w-1
    repository: memory:{}
    bound: dailyCeilingMax
    value: 150
    expires: 2099-12-31
    reason: quarter-end migration
    signedBy: memory:u-platform
"#,
        ids::REPO
    );
    w.company_layer("allowed", &extra);
    // The profile asks for more than the company's bound of 100; the waiver lets it.
    w.head_profile(&family::profile_yaml("").replace(
        "  modelPatchCheck: 0\n",
        "  modelPatchCheck: 0\n  dailyCeiling: 150\n",
    ));
}

#[then("the loosened value shows the waiver layer, its expiry and its reason")]
async fn waiver_layer(w: &mut PlowWorld) {
    let r = w.last().clone();
    r.assert_status(200);
    let v = value(w, "budget.dailyCeiling");
    assert_eq!(
        (v.get("value"), v.get("layer")),
        (Some(&json!(150)), Some(&json!("waiver"))),
        "the loosened daily ceiling does not show the waiver layer; {v}"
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
        let before = w.mark();
        let r = match name.as_str() {
            "the call carries no valid token" => w.explain(Caller::Garbage, None).await,
            "the caller cannot read the repository" => {
                let c = w.person(ids::OUTSIDER);
                w.explain(c, None).await
            }
            "the SHA is on an unprotected branch" => {
                // The branch holds main's tree, so its config could be read; only its
                // protection is missing.
                w.host.with(|s| s.commit(ids::REPO, "feature/x", "f1", &[]));
                let c = w.person(ids::MEMBER);
                w.explain(c, Some("f1")).await
            }
            other => panic!("unmapped case: {other}"),
        };
        w.case(&name, status, &code, Some(r), before);
    }
}

#[given("a company and a team that both turn plow merge on, for a repository whose CI has the run proof `read_back`")]
async fn merge_on_read_back(w: &mut PlowWorld) {
    w.company_layer("allowed", "");
    w.head_profile(&family::profile_yaml("").replace("merge: off", "merge: on"));
    w.host
        .with(|s| s.manifest_ci.run_proof = Some(plow_protocol::RunProofKind::ReadBack));
}

#[then("plow merge shows as off from the invariant layer, naming the capability run_proof")]
async fn merge_off_invariant(w: &mut PlowWorld) {
    w.last().clone().assert_status(200);
    let v = value(w, "merge");
    assert!(is_off(&v), "plow merge is not off; {v}");
    assert_eq!(v.get("layer"), Some(&json!("invariant")), "{v}");
    assert_eq!(v.get("capability"), Some(&json!("run_proof")), "{v}");
}
