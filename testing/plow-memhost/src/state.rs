//! The host's facts, as a test arranges them. `None` in an `Option` that stands for a host
//! answer means the host does not show it, so the adapter cannot read it.

use plow_ports::code_host::{ApprovalPolicy, BotPosture, CommentKind, PullRequestState};
use plow_ports::events::WebhookHealth;
use plow_ports::manifest::{
    CapabilitiesManifest, CapabilityEntry, MarkupCategory, MarkupItem, MarkupList,
    PermissionMapping, WriteOperation,
};
use plow_ports::{ActorKind, PermissionLevel};
use plow_protocol::{Capability, RunProofKind};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone, Default)]
pub struct Protection {
    pub protected: bool,
    /// The rule, account or key that makes the branch unprotected.
    pub reason: Option<String>,
    /// The adapter cannot read the rule's exceptions.
    pub unreadable: bool,
}

#[derive(Debug, Clone, Default)]
pub struct Branch {
    pub head: String,
    /// Every commit reachable from the head, by ancestry.
    pub commits: BTreeSet<String>,
    pub protection: Protection,
}

#[derive(Debug, Clone, Default)]
pub struct Tag {
    pub commit: String,
    pub protected: bool,
}

#[derive(Debug, Clone)]
pub struct Repo {
    pub id: String,
    pub path: String,
    pub namespaces: Vec<String>,
    pub default_branch: String,
    pub branches: BTreeMap<String, Branch>,
    pub tags: BTreeMap<String, Tag>,
    /// Files at each commit.
    pub files: BTreeMap<String, BTreeMap<String, String>>,
    pub approval_policy: Option<ApprovalPolicy>,
    pub bot_posture: Option<BotPosture>,
    pub webhook: WebhookHealth,
    /// The webhook's signing secret; `None` for a webhook that has none.
    pub webhook_secret: Option<String>,
    /// Whether a CI of this repository would expose a machine token to a run of an unmerged
    /// commit; `None` when the adapter cannot tell.
    pub machine_token_exposed: Option<bool>,
    pub next_pr: u64,
}

#[derive(Debug, Clone)]
pub struct PullRequestFacts {
    pub repo: String,
    pub number: String,
    pub head: String,
    pub base: String,
    pub base_branch: String,
    pub head_branch: String,
    pub head_repo: String,
    pub state: PullRequestState,
    pub draft: bool,
    pub author: String,
    pub pushers: Option<Vec<String>>,
    pub approvals: Vec<(String, Option<String>)>,
    pub body: String,
    pub title: String,
    pub merged_by: Option<String>,
    pub merged_head: Option<String>,
    pub base_head_before: Option<String>,
    pub threads: Vec<String>,
    pub markers: Vec<MarkerFact>,
    pub statuses: Vec<(String, String)>,
    pub checks_state: String,
    pub check_runs: Vec<String>,
    /// Whether this pull request reverts another.
    pub reverts: Option<String>,
}

#[derive(Debug, Clone)]
pub struct MarkerFact {
    pub marker: String,
    pub set: bool,
    pub actor: Option<String>,
    pub at: String,
}

#[derive(Debug, Clone)]
pub struct CommentFact {
    pub id: String,
    pub repo: String,
    /// `pr:<n>` or `issue:<id>`.
    pub on: String,
    pub author: String,
    pub body: String,
    pub kind: CommentKind,
    pub edited: bool,
    pub seq: u64,
}

#[derive(Debug, Clone)]
pub struct ThreadFact {
    pub id: String,
    pub resolved: bool,
    pub resolved_by: Option<String>,
    pub text_unchanged: bool,
    pub body: String,
}

#[derive(Debug, Clone)]
pub struct IssueFact {
    pub id: String,
    pub repo: String,
    pub body: String,
    pub attachments: Vec<String>,
    pub changed_at: Option<String>,
    /// The tracker account of the author and of the start signal's actor.
    pub author_account: String,
    pub start_account: Option<String>,
    pub start_at: String,
    pub open: bool,
    pub title: String,
}

#[derive(Debug, Clone, Default)]
pub struct CiProject {
    pub id: String,
    pub repo: String,
    /// The hardening items (1 to 9) that fail; an item in `unreadable` the adapter cannot read.
    pub hardening_failing: BTreeMap<u8, String>,
    pub hardening_unreadable: BTreeSet<u8>,
    /// The CI's variables and secrets for this project, by name; the host masks their values in
    /// the logs it gives.
    pub variables: BTreeMap<String, String>,
    /// Items that fail only at one commit of the CI definition.
    pub hardening_failing_at: BTreeMap<String, BTreeMap<u8, String>>,
    /// Protected CI paths of the repository, and whether the list is complete.
    pub protected_paths: Vec<String>,
    pub protected_paths_complete: bool,
}

#[derive(Debug, Clone)]
pub struct RunFacts {
    pub id: String,
    pub project: String,
    pub branch: Option<String>,
    pub commit: String,
    /// `attempt` or a step's name, as the core started it; `None` for a run the core did not
    /// start, such as one a person started by hand.
    pub core_run: Option<String>,
    pub attempt_id: Option<String>,
    pub start_value: Option<String>,
    pub state: plow_ports::ci::RunState,
    pub executions: u32,
    pub started_how: String,
    pub started_by: Option<String>,
    pub by_hand: Option<bool>,
    pub failure_reason: Option<String>,
    pub timeout_seconds: Option<u64>,
    pub output: Vec<String>,
    /// Artifacts by name; more than one entry under a name is a second artifact of that name.
    pub artifacts: BTreeMap<String, Vec<ArtifactFact>>,
    pub failed_logs: String,
    pub definition_sources: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct ArtifactFact {
    pub bytes: Vec<u8>,
    /// The execution it comes from, as the host's record attributes it.
    pub execution: u32,
    /// The digest the host's record holds, if any.
    pub recorded_digest: Option<String>,
}

/// A move of a branch to a new commit with these files: (repository, branch, sha, files).
pub type BranchMove = (String, String, String, Vec<(String, String)>);

/// Faults a test injects to make the in-memory host behave like a broken adapter, so that the
/// conformance suite can be shown to catch it.
#[derive(Debug, Clone, Default)]
pub struct Faults {
    /// Answers `write` for an actor whose permission the host does not show.
    pub guess_write_for_unreadable_permission: bool,
    /// Accepts a call signed by a key the run published after its first one.
    pub accept_later_key: bool,
    /// Passes the hardening check for a setting it cannot read.
    pub pass_unreadable_hardening: bool,
    /// Somebody pushes to a pull request's head branch between the core's read of the head and
    /// its `mergeAtHead`, so the host refuses the merge because the head moved.
    pub push_before_merge: bool,
    /// The next push reaches the host, but its answer is lost: the caller sees a timeout.
    pub lose_next_push_answer: bool,
}

#[derive(Debug, Clone, Default)]
pub struct Outage {
    pub code_host: bool,
    pub ci: bool,
    pub tracker: bool,
}

#[derive(Debug, Clone)]
pub struct HostState {
    pub manifest_code_host: CapabilitiesManifest,
    pub manifest_ci: CapabilitiesManifest,
    pub markup_list: Option<MarkupList>,
    pub tracker_markup_list: Option<MarkupList>,
    pub write_surface: Option<Vec<WriteOperation>>,
    pub permission_mapping: Option<PermissionMapping>,
    pub hardening_checklist: Option<Vec<(u8, String)>>,
    pub idempotency_key_variable: Option<String>,
    pub bot_account: String,

    pub repos: BTreeMap<String, Repo>,
    /// Actor kinds by stable id; an actor missing here, or `None`, has a kind the host does not
    /// report.
    pub actors: BTreeMap<String, Option<ActorKind>>,
    /// Display names, which never decide anything.
    pub actor_names: BTreeMap<String, String>,
    /// Direct permission by (repo, actor); `None` the host does not show.
    pub permissions: BTreeMap<(String, String), Option<PermissionLevel>>,
    /// Permission through a namespace, by (namespace, actor).
    pub namespace_permissions: BTreeMap<(String, String), PermissionLevel>,
    /// May merge to a protected branch, by (repo, actor); missing means cannot tell.
    pub may_merge: BTreeMap<(String, String), bool>,

    pub pull_requests: BTreeMap<(String, String), PullRequestFacts>,
    pub comments: BTreeMap<String, CommentFact>,
    pub threads: BTreeMap<String, ThreadFact>,

    pub tracker_configured: bool,
    pub tracker_separate: bool,
    pub issues: BTreeMap<String, IssueFact>,
    /// The company layer's mapping of tracker accounts onto code host actors.
    pub tracker_mapping: BTreeMap<String, Vec<String>>,

    pub ci_projects: BTreeMap<String, CiProject>,
    pub runs: BTreeMap<String, RunFacts>,
    pub queue_items: BTreeMap<String, Option<String>>,
    /// Whether `startRun` answers with a queue item instead of a run.
    pub start_answers_queue_item: bool,
    /// Whether `startRun` gives no reference at all.
    pub start_gives_no_reference: bool,
    pub seen_nonces: BTreeSet<String>,
    pub next_id: u64,

    pub outage: Outage,
    pub faults: Faults,
    /// A one-shot move of a branch, made inside the next `startRun`: after whatever the core
    /// checked before it asked, and before the run starts. (repository, branch, sha, files).
    pub move_branch_on_start: Option<BranchMove>,
    /// A workload identity profile the CI adapter publishes instead of its own.
    pub profile_override: Option<plow_ports::manifest::WorkloadIdentityProfile>,
    pub bot_tokens_issued: Vec<(String, u64)>,
}

impl Default for Repo {
    fn default() -> Self {
        Self {
            id: String::new(),
            path: String::new(),
            namespaces: Vec::new(),
            default_branch: "main".into(),
            branches: BTreeMap::new(),
            tags: BTreeMap::new(),
            files: BTreeMap::new(),
            approval_policy: None,
            bot_posture: None,
            webhook: WebhookHealth::None,
            webhook_secret: None,
            machine_token_exposed: Some(false),
            next_pr: 1,
        }
    }
}

pub fn full_markup_list() -> MarkupList {
    use MarkupCategory::*;
    let item = |category, description: &str, example: &str| MarkupItem {
        category,
        description: description.into(),
        example: example.into(),
    };
    MarkupList {
        items: vec![
            item(Command, "a slash command the host runs", "/approve"),
            item(Command, "a slash command the host runs", "/merge"),
            item(Mention, "a mention of a user or team", "@maintainer"),
            item(
                SuggestionBlock,
                "a suggestion block",
                "```suggestion\nx\n```",
            ),
            item(ClosingKeyword, "an issue-closing keyword", "Closes #12"),
            item(CommitTrailer, "a commit trailer", "Signed-off-by: x <x@y>"),
            item(
                StateTitlePrefix,
                "a title prefix that changes state",
                "Draft:",
            ),
            item(CiSkip, "a string that makes CI skip a run", "[skip ci]"),
            item(TimeTracking, "time-tracking text", "/spend 1h"),
        ],
        absent_on_host: vec![],
    }
}

pub fn safe_write_surface() -> Vec<WriteOperation> {
    [
        "push",
        "openOrUpdatePullRequest",
        "markReady",
        "mergeAtHead",
        "postComment",
        "postThread",
        "setMarker",
        "clearMarker",
        "setStatus",
        "openRevertPullRequest",
        "openIssue",
    ]
    .iter()
    .map(|n| WriteOperation {
        name: (*n).into(),
        approves: false,
        changes_approval_policy: false,
        changes_branch_protection: false,
        changes_permission: false,
    })
    .collect()
}

pub fn manifest(
    capabilities: &[Capability],
    run_proof: Option<RunProofKind>,
) -> CapabilitiesManifest {
    CapabilitiesManifest {
        schema: "plow/capabilities".into(),
        adapter: crate::ADAPTER.into(),
        host_versions: vec!["1".into()],
        capabilities: capabilities
            .iter()
            .map(|c| CapabilityEntry {
                capability: *c,
                present: true,
                host_versions: vec![],
            })
            .collect(),
        run_proof,
        bot_token_max_lifetime_seconds: Some(600),
        project_ids_unstable: false,
        irremovable_job_rights: vec![],
    }
}

impl Default for HostState {
    fn default() -> Self {
        use Capability::*;
        let mut permission_mapping = PermissionMapping::default();
        for (role, level) in [
            ("guest", PermissionLevel::Read),
            ("reporter", PermissionLevel::Triage),
            ("developer", PermissionLevel::Write),
            ("maintainer", PermissionLevel::Maintain),
            ("owner", PermissionLevel::Admin),
        ] {
            permission_mapping.roles.insert(role.into(), level);
        }
        Self {
            manifest_code_host: manifest(
                &[
                    MergeAtHead,
                    ApprovalsEnforced,
                    LabelHistory,
                    ThreadResolver,
                    MarkupSanitizer,
                    DeliveryAuth,
                ],
                None,
            ),
            manifest_ci: manifest(
                &[RunProof, RunReference, RunArtifact, DeliveryAuth],
                Some(RunProofKind::Signed),
            ),
            markup_list: Some(full_markup_list()),
            tracker_markup_list: Some(full_markup_list()),
            write_surface: Some(safe_write_surface()),
            permission_mapping: Some(permission_mapping),
            hardening_checklist: Some((1..=9).map(|i| (i, format!("item {i}"))).collect()),
            idempotency_key_variable: Some("MEMORY_JOB_RETRY_KEY".into()),
            bot_account: "bot-applier".into(),
            repos: BTreeMap::new(),
            actors: BTreeMap::new(),
            actor_names: BTreeMap::new(),
            permissions: BTreeMap::new(),
            namespace_permissions: BTreeMap::new(),
            may_merge: BTreeMap::new(),
            pull_requests: BTreeMap::new(),
            comments: BTreeMap::new(),
            threads: BTreeMap::new(),
            tracker_configured: true,
            tracker_separate: false,
            issues: BTreeMap::new(),
            tracker_mapping: BTreeMap::new(),
            ci_projects: BTreeMap::new(),
            runs: BTreeMap::new(),
            queue_items: BTreeMap::new(),
            start_answers_queue_item: false,
            start_gives_no_reference: false,
            seen_nonces: BTreeSet::new(),
            next_id: 1000,
            outage: Outage::default(),
            faults: Faults::default(),
            move_branch_on_start: None,
            profile_override: None,
            bot_tokens_issued: Vec::new(),
        }
    }
}

/// Arranging helpers, so that a test states facts in the host's own terms.
impl HostState {
    pub fn fresh_id(&mut self, prefix: &str) -> String {
        self.next_id += 1;
        format!("{prefix}{}", self.next_id)
    }

    pub fn actor(&mut self, id: &str, kind: Option<ActorKind>) {
        self.actors.insert(id.into(), kind);
    }

    pub fn grant(&mut self, repo: &str, actor: &str, level: Option<PermissionLevel>) {
        self.permissions.insert((repo.into(), actor.into()), level);
    }

    /// A repository with a protected default branch whose head is `head`, and the bot's
    /// posture and approval policy every requirement expects of a healthy repository.
    pub fn repo(&mut self, id: &str, namespaces: &[&str], head: &str) -> &mut Repo {
        let mut branch = Branch {
            head: head.into(),
            ..Branch::default()
        };
        branch.commits.insert(head.into());
        branch.protection.protected = true;
        let repo = Repo {
            id: id.into(),
            path: format!("group/{id}"),
            namespaces: namespaces.iter().map(|s| (*s).into()).collect(),
            approval_policy: Some(ApprovalPolicy {
                required: 1,
                excludes_author_and_committers: true,
                code_owners: false,
                enforced: true,
            }),
            bot_posture: Some(BotPosture {
                permission: PermissionLevel::Write,
                approval_counts_on_own_pull_requests: false,
                approval_counts_on_others_pull_requests: false,
                can_change_approval_policy: false,
                can_change_branch_protection: false,
                can_change_permissions: false,
            }),
            ..Repo::default()
        };
        self.repos.insert(id.into(), repo);
        let repo = self.repos.get_mut(id).expect("just inserted");
        repo.branches.insert("main".into(), branch);
        repo
    }

    /// Adds a commit on top of a branch, with files changed.
    pub fn commit(&mut self, repo: &str, branch: &str, sha: &str, files: &[(&str, &str)]) {
        let r = self.repos.get_mut(repo).expect("repo arranged");
        if !r.branches.contains_key(branch) {
            // A new branch starts at the default branch's head, with its history and tree.
            let from = r
                .branches
                .get(&r.default_branch)
                .cloned()
                .unwrap_or_default();
            r.branches.insert(
                branch.into(),
                Branch {
                    head: from.head,
                    commits: from.commits,
                    protection: Protection::default(),
                },
            );
        }
        let b = r.branches.entry(branch.into()).or_default();
        let parent = b.head.clone();
        b.head = sha.into();
        b.commits.insert(sha.into());
        let mut tree = r.files.get(&parent).cloned().unwrap_or_default();
        for (p, c) in files {
            tree.insert((*p).into(), (*c).into());
        }
        r.files.insert(sha.into(), tree);
    }

    pub fn ci_project(&mut self, id: &str, repo: &str) -> &mut CiProject {
        self.ci_projects.insert(
            id.into(),
            CiProject {
                id: id.into(),
                repo: repo.into(),
                protected_paths: vec![".memory-ci.yml".into(), ".memory-ci/".into()],
                protected_paths_complete: true,
                ..CiProject::default()
            },
        );
        self.ci_projects.get_mut(id).expect("just inserted")
    }

    /// The runs the core started, in the order it started them.
    pub fn core_runs(&self) -> Vec<&RunFacts> {
        let mut v: Vec<&RunFacts> = self
            .runs
            .values()
            .filter(|r| r.core_run.is_some())
            .collect();
        v.sort_by_key(|r| {
            r.id.trim_start_matches(|c: char| !c.is_ascii_digit())
                .parse::<u64>()
                .unwrap_or(0)
        });
        v
    }

    pub fn pr(&self, repo: &str, number: &str) -> Option<&PullRequestFacts> {
        self.pull_requests.get(&(repo.into(), number.into()))
    }

    pub fn effective_permission(&self, repo: &str, actor: &str) -> Option<PermissionLevel> {
        let direct = self.permissions.get(&(repo.into(), actor.into())).cloned();
        if let Some(None) = direct {
            return None;
        }
        let mut best = direct.flatten().unwrap_or(PermissionLevel::None);
        if let Some(r) = self.repos.get(repo) {
            for ns in &r.namespaces {
                if let Some(l) = self.namespace_permissions.get(&(ns.clone(), actor.into())) {
                    best = best.max(*l);
                }
            }
        }
        Some(best)
    }
}
