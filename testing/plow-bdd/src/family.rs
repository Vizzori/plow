//! The standard arrangement every scenario starts from, in the host's own terms, and the config
//! files plow's config resolver reads from protected branches.
//!
//! No feature in the family docs gives the schema of plow's config files yet. The files below
//! follow a provisional schema, `plow/config v0`, written down in
//! `docs/testing/config-schema-v0.md`; it is a test seam that the implementation must accept, or
//! that changes here together with the requirement that defines it.

use plow_memhost::MemHost;
use plow_ports::{ActorKind, PermissionLevel};

/// Stable ids of the standard arrangement.
pub mod ids {
    pub const COMPANY_REPO: &str = "1";
    pub const COMPANY_NS: &str = "ns-co";
    pub const TEAM: &str = "team-a";
    pub const TEAM_NS: &str = "ns-team";
    pub const REPO: &str = "4711";
    pub const REPO_PROJECT: &str = "p-4711";
    pub const ATTEMPTS_REPO: &str = "attempts";
    pub const ATTEMPTS_PROJECT: &str = "p-attempts";
    pub const TRUSTED_REPO: &str = "trusted";
    pub const TRUSTED_PROJECT: &str = "p-trusted";
    pub const BASE: &str = "b0";
    pub const COMPANY_SHA: &str = "co0";
    pub const REQUESTER: &str = "u-req";
    pub const MEMBER: &str = "u-member";
    pub const READER: &str = "u-reader";
    pub const OUTSIDER: &str = "u-outsider";
    pub const LEAD: &str = "u-lead";
    pub const SECURITY_OWNER: &str = "u-sec";
    pub const BOT: &str = "bot-applier";
    pub const SWEEP_MACHINE: &str = "m-sweep";
    pub const GATE_MACHINE: &str = "m-gate";
    pub const DRIVER_MACHINE: &str = "m-cron";
    pub const DAEMON_MACHINE: &str = "m-daemon";
}

/// AGENTS.md as the target repository holds it at the base SHA.
pub const BASE_AGENTS_MD: &str = "BASE-AGENTS: run the tests before you finish\n";

/// The company layer: bounds, teams, CI projects, machine identities and people.
pub fn company_yaml(merge_bound: &str) -> String {
    use ids::*;
    format!(
        r#"schema: plow/config v0
layer: company
bounds:
  plowMerge: {merge_bound}          # allowed | forbidden
  dailyCeilingMax: 100
  minimumCheck: tests
teams:
  - id: {TEAM}
    namespace: memory:{TEAM_NS}
    monthlyBudget: 1000
    dailyCeiling: 100
    budgetAlertPercents: [50, 80, 100]
    attemptsRepository: memory:{ATTEMPTS_REPO}
    attemptsCiProject: memory:{ATTEMPTS_PROJECT}
    trustedRepository: memory:{TRUSTED_REPO}
    trustedCiProject: memory:{TRUSTED_PROJECT}
    trustedRepositoryMaintainers: [memory:u-platform]
    teamLead: memory:{LEAD}
    securityOwner: memory:{SECURITY_OWNER}
    platformOnCall: memory:u-oncall
    chatChannel: team-a-plow
ciProjects:
  memory:{REPO_PROJECT}: memory:{REPO}
  memory:{ATTEMPTS_PROJECT}: memory:{ATTEMPTS_REPO}
  memory:{TRUSTED_PROJECT}: memory:{TRUSTED_REPO}
machineIdentities:
  - name: {SWEEP_MACHINE}
    steps: [sweepRepository]
    repositories: [memory:{REPO}]
  - name: {GATE_MACHINE}
    steps: [reportGateResult]
    repositories: [memory:{REPO}]
  - name: {DRIVER_MACHINE}
    steps: [intakeTask, createAttempt, requestStepRun, reviewChange, reconcileMerge, postCommand, getTask, getAttempt, explainConfig]
    repositories: [memory:{REPO}]
  - name: {DAEMON_MACHINE}
    daemon: true
    steps: [reconcileMerge, postCommand, sweepRepository, createAttempt, requestStepRun]
    repositories: [memory:{REPO}]
signInMapping: {{}}                 # the sign-in is the code host's own: a subject is a code host user id
"#
    )
}

/// The namespace layer of the team, found by the namespace's stable id.
pub fn namespace_yaml() -> String {
    "schema: plow/config v0\nlayer: namespace\nspecSource: openspec\n".into()
}

/// The repository layer and its one profile.
pub fn repository_yaml() -> String {
    r#"schema: plow/config v0
layer: repository
team: team-a
profiles: [default]
"#
    .into()
}

pub fn profile_yaml(extra: &str) -> String {
    format!(
        r#"schema: plow/config v0
layer: profile
name: default
harness: opencode
model: cheap-model
stages: [plan, tests, code]          # the stages the profile turns on; no order is required
testsFirst: false
budget:
  task: 20
  perAttempt: 4
  modelPatchCheck: 0
limits:
  attemptsPerStage: 3
  fixCiRounds: 2
  concurrentTasks: 4
commands:
  test: ["cargo test"]
  timeLimitSeconds: 900
allowedPaths: ["src/", "tests/"]
sizeCap: 2000
merge: off                          # off | shadow | on
{extra}"#
    )
}

/// A profile with its own task budget and per-attempt limit, in the team's budget unit.
pub fn profile_with(task: u32, per_attempt: u32, model_patch_check: u32, extra: &str) -> String {
    profile_yaml(extra)
        .replace("  task: 20\n", &format!("  task: {task}\n"))
        .replace(
            "  perAttempt: 4\n",
            &format!("  perAttempt: {per_attempt}\n"),
        )
        .replace(
            "  modelPatchCheck: 0\n",
            &format!("  modelPatchCheck: {model_patch_check}\n"),
        )
}

/// Arranges the standard family on the in-memory host: the company's config repository, the
/// target repository with its config at the protected head, the team's attempts and trusted
/// repositories with passing hardening, and the people.
pub fn arrange(host: &MemHost, profile_extra: &str, merge_bound: &str) {
    use ids::*;
    host.with(|s| {
        s.repo(COMPANY_REPO, &[COMPANY_NS], COMPANY_SHA);
        s.commit(
            COMPANY_REPO,
            "main",
            COMPANY_SHA,
            &[
                ("plow/company.yaml", &company_yaml(merge_bound)),
                (
                    &format!("plow/namespaces/{TEAM_NS}.yaml"),
                    &namespace_yaml(),
                ),
            ],
        );
        s.repo(REPO, &[COMPANY_NS, TEAM_NS], BASE);
        s.commit(
            REPO,
            "main",
            BASE,
            &[
                (".plow/config.yaml", &repository_yaml()),
                (".plow/profiles/default.yaml", &profile_yaml(profile_extra)),
                (
                    "openspec/changes/add-thing/tasks.md",
                    "- [ ] 1.1 Add the thing\n- [ ] 1.2 Test the thing\n",
                ),
                ("src/lib.rs", "pub fn thing() {}\n"),
                ("AGENTS.md", BASE_AGENTS_MD),
                ("Cargo.lock", "# lock\n"),
                (".memory-ci.yml", "jobs: {}\n"),
            ],
        );
        s.ci_project(REPO_PROJECT, REPO);
        s.repo(ATTEMPTS_REPO, &[COMPANY_NS, TEAM_NS], "at0");
        s.commit(
            ATTEMPTS_REPO,
            "main",
            "at0",
            &[(".memory-ci.yml", "jobs: {attempt: {}}\n")],
        );
        s.ci_project(ATTEMPTS_PROJECT, ATTEMPTS_REPO);
        s.repo(TRUSTED_REPO, &[COMPANY_NS], "tr0");
        s.commit(
            TRUSTED_REPO,
            "main",
            "tr0",
            &[(".memory-ci.yml", "jobs: {step: {}}\n")],
        );
        s.ci_project(TRUSTED_PROJECT, TRUSTED_REPO);

        for (id, kind) in [
            (REQUESTER, ActorKind::Person),
            (MEMBER, ActorKind::Person),
            (READER, ActorKind::Person),
            (OUTSIDER, ActorKind::Person),
            (LEAD, ActorKind::Person),
            (SECURITY_OWNER, ActorKind::Person),
            ("u-platform", ActorKind::Person),
            ("u-oncall", ActorKind::Person),
            (BOT, ActorKind::Bot),
            ("launcher-attempts", ActorKind::Service),
            ("launcher-steps", ActorKind::Service),
            ("trigger-identity", ActorKind::Service),
        ] {
            s.actor(id, Some(kind));
        }
        for (id, level) in [
            (REQUESTER, PermissionLevel::Write),
            (MEMBER, PermissionLevel::Write),
            (READER, PermissionLevel::Read),
            (OUTSIDER, PermissionLevel::None),
            (LEAD, PermissionLevel::Maintain),
            (SECURITY_OWNER, PermissionLevel::Write),
            (BOT, PermissionLevel::Write),
        ] {
            s.grant(REPO, id, Some(level));
        }
        s.may_merge.insert((REPO.into(), REQUESTER.into()), true);
        s.may_merge.insert((REPO.into(), MEMBER.into()), true);
        s.bot_account = BOT.into();
    });
}
