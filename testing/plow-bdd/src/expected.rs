//! The scenarios that fail today, by name, checked both ways: one that fails and is not on the
//! list turns the suite red, and so does a listed one that passes, fails for another reason or
//! no longer exists. The list is `testing/plow-bdd/expected-failures.txt`.

use cucumber::event::{ScenarioFinished, StepError};
use std::collections::{BTreeMap, BTreeSet};

/// `Requirement-ID` and scenario name: names alone repeat across requirements.
pub type Key = (String, String);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    Passed,
    /// A step no definition matches.
    NoSteps,
    /// The scenario's own `BLOCKED:` panic.
    Blocked,
    /// An assertion about the core failed.
    Red,
    /// The harness, not the core: never an expected failure.
    Harness(String),
}

/// What a failure says when the harness broke instead of the core answering wrongly.
const HARNESS: &[&str] = &[
    "starting plow-core",
    "could not start plow-core",
    "no answer: ",
    "creating the scenario's database",
    "connecting to ",
    "starting a Postgres container",
];

pub fn classify(finished: &ScenarioFinished) -> Outcome {
    match finished {
        ScenarioFinished::StepPassed => Outcome::Passed,
        ScenarioFinished::StepSkipped | ScenarioFinished::StepFailed(_, _, StepError::NotFound) => {
            Outcome::NoSteps
        }
        ScenarioFinished::StepFailed(_, _, StepError::Panic(info)) => {
            let text = info
                .downcast_ref::<String>()
                .cloned()
                .or_else(|| info.downcast_ref::<&str>().map(|s| (*s).to_string()))
                .unwrap_or_default();
            if HARNESS.iter().any(|m| text.contains(m)) {
                Outcome::Harness(text)
            } else if text.starts_with("BLOCKED") {
                Outcome::Blocked
            } else {
                Outcome::Red
            }
        }
        other => Outcome::Harness(format!("{other:?}")),
    }
}

/// `<reason>\t<Requirement-ID>\t<scenario>`; `#` starts a comment line.
pub fn parse(text: &str) -> Result<BTreeMap<Key, Outcome>, String> {
    let mut out = BTreeMap::new();
    for (i, line) in text.lines().enumerate() {
        if line.trim().is_empty() || line.starts_with('#') {
            continue;
        }
        let mut f = line.splitn(3, '\t');
        let (Some(reason), Some(req), Some(name)) = (f.next(), f.next(), f.next()) else {
            return Err(format!("line {}: not three tab-separated fields", i + 1));
        };
        let reason = match reason {
            "no-steps" => Outcome::NoSteps,
            "blocked" => Outcome::Blocked,
            "red" => Outcome::Red,
            other => return Err(format!("line {}: unknown reason {other}", i + 1)),
        };
        if out.insert((req.into(), name.into()), reason).is_some() {
            return Err(format!("line {}: listed twice", i + 1));
        }
    }
    Ok(out)
}

/// Every way the run differs from the list; empty means the run is exactly as expected.
pub fn differences(
    listed: &BTreeMap<Key, Outcome>,
    known: &BTreeSet<Key>,
    selected: &BTreeSet<Key>,
    outcomes: &BTreeMap<Key, Outcome>,
) -> Vec<String> {
    let mut out = Vec::new();
    for k in listed.keys().filter(|k| !known.contains(*k)) {
        out.push(format!(
            "listed, but no feature file has it: {} / {}",
            k.0, k.1
        ));
    }
    for k in selected {
        let name = format!("{} / {}", k.0, k.1);
        match (listed.get(k), outcomes.get(k)) {
            (_, None) => out.push(format!("selected, but it never finished: {name}")),
            (_, Some(Outcome::Harness(why))) => {
                out.push(format!("the harness failed: {name}: {why}"))
            }
            (None, Some(Outcome::Passed)) => {}
            (Some(_), Some(Outcome::Passed)) => {
                out.push(format!("passes now, take it off the list: {name}"));
            }
            (None, Some(o)) => out.push(format!("fails and is not listed ({o:?}): {name}")),
            (Some(want), Some(got)) if want != got => {
                out.push(format!("listed as {want:?} but fails as {got:?}: {name}"));
            }
            _ => {}
        }
    }
    out
}

/// How many selected scenarios fail exactly as the list says.
pub fn as_listed(listed: &BTreeMap<Key, Outcome>, outcomes: &BTreeMap<Key, Outcome>) -> usize {
    outcomes
        .iter()
        .filter(|(k, o)| listed.get(*k) == Some(*o))
        .count()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(name: &str) -> Key {
        ("PLOW-X".into(), name.into())
    }

    #[test]
    fn the_list_is_checked_both_ways() {
        let listed = parse("# why\nred\tPLOW-X\ta\nblocked\tPLOW-X\tb\n").expect("a list");
        let all: BTreeSet<Key> = ["a", "b", "c"].map(key).into();
        let run = |a, b, c| BTreeMap::from([(key("a"), a), (key("b"), b), (key("c"), c)]);
        let diff = |o| differences(&listed, &all, &all, &o).len();
        use Outcome::*;
        assert_eq!(diff(run(Red, Blocked, Passed)), 0);
        assert_eq!(diff(run(Passed, Blocked, Passed)), 1, "a listed one passes");
        assert_eq!(diff(run(Red, Blocked, Red)), 1, "an unlisted one fails");
        assert_eq!(diff(run(Red, Red, Passed)), 1, "another reason");
        assert_eq!(
            diff(run(Harness("x".into()), Blocked, Passed)),
            1,
            "the harness broke"
        );
        let without_a: BTreeSet<Key> = ["b", "c"].map(key).into();
        let o = BTreeMap::from([(key("b"), Blocked), (key("c"), Passed)]);
        assert_eq!(
            differences(&listed, &without_a, &without_a, &o).len(),
            1,
            "a stale line"
        );
    }

    #[test]
    fn a_malformed_list_is_refused() {
        assert!(parse("red PLOW-X a").is_err());
        assert!(parse("later\tPLOW-X\ta").is_err());
        assert!(parse("red\tPLOW-X\ta\nred\tPLOW-X\ta").is_err());
    }
}
