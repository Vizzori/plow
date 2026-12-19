//! The code host port (PLOW-PORT-CODE-HOST).

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

use crate::manifest::{CapabilitiesManifest, MarkupList, PermissionMapping, WriteOperation};
use crate::{
    ActorKind, ActorRef, CommentRef, IssueRef, NamespaceRef, PermissionLevel, PortResult,
    PullRequestRef, RepoRef, Sha, ThreadRef,
};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResolvedRepository {
    pub repository: RepoRef,
    /// The chain of namespaces, outermost first, by stable id.
    pub namespaces: Vec<NamespaceRef>,
    pub default_branch: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "ask", rename_all = "snake_case")]
pub enum ProtectedHeadQuery {
    /// Whether a branch is protected now, and whether a commit is on it by ancestry.
    Branch {
        repository: RepoRef,
        branch: String,
        commit: Option<Sha>,
    },
    /// The head of the default branch, for the base commit pinned at intake.
    DefaultHead { repository: RepoRef },
    /// Whether a tag is protected now, and its commit.
    Tag { repository: RepoRef, tag: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProtectedHeadAnswer {
    pub protected: bool,
    /// For a branch query with a commit: whether the commit is reachable from the head.
    pub commit_on_branch: Option<bool>,
    pub head: Option<Sha>,
    /// When the answer is no: the rule, account or key that makes it so.
    pub reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Approval {
    pub approver: ActorRef,
    /// The head it was given at; `None` when the host cannot tell.
    pub at_head: Option<Sha>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PullRequest {
    pub reference: PullRequestRef,
    pub head: Sha,
    pub base: Sha,
    pub base_branch: String,
    pub head_branch: String,
    pub head_repository: RepoRef,
    pub state: PullRequestState,
    pub draft: bool,
    pub author: ActorRef,
    /// Who pushed each commit, from the host's own record; `None` when the host cannot tell.
    pub pushers: Option<Vec<ActorRef>>,
    pub approvals: Vec<Approval>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PullRequestState {
    Open,
    Merged,
    Closed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum MergeOutcome {
    Merged {
        merge_commit: Sha,
    },
    HeadMoved,
    PolicyRefused {
        reason: String,
    },
    /// The host's answer was unclear; it counts as not merged.
    Unclear,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MergeRecord {
    pub pull_request: PullRequestRef,
    pub merged_by: ActorRef,
    pub merged_head: Sha,
    pub base_branch: String,
    pub base_head_before: Sha,
    pub approvals: Vec<Approval>,
    pub threads: Vec<ThreadRef>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApprovalPolicy {
    pub required: u32,
    pub excludes_author_and_committers: bool,
    pub code_owners: bool,
    /// True only when the host really blocks a merge that lacks the approvals.
    pub enforced: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CommentKind {
    PullRequest,
    Review,
    Issue,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Comment {
    pub reference: CommentRef,
    pub author: ActorRef,
    pub body: String,
    pub kind: CommentKind,
    pub edited: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Thread {
    pub reference: ThreadRef,
    pub resolved: bool,
    /// Who resolved it; `None` when the host cannot name them.
    pub resolved_by: Option<ActorRef>,
    pub text_unchanged: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MarkerEvent {
    pub marker: String,
    pub set: bool,
    /// Who set or cleared it; `None` when the host cannot name them.
    pub actor: Option<ActorRef>,
    pub at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Actor {
    pub reference: ActorRef,
    pub kind: ActorKind,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PermissionAnswer {
    pub level: PermissionLevel,
    /// For a protected branch the core named: whether the actor may merge to it. `false` while
    /// the adapter cannot tell.
    pub may_merge: Option<bool>,
}

/// Why the core reads a permission: to grant a right, or to check that an account holds no more
/// than it should.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PermissionPurpose {
    Grant,
    Cap,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BotPosture {
    pub permission: PermissionLevel,
    pub approval_counts_on_own_pull_requests: bool,
    pub approval_counts_on_others_pull_requests: bool,
    pub can_change_approval_policy: bool,
    pub can_change_branch_protection: bool,
    pub can_change_permissions: bool,
}

impl BotPosture {
    /// Whether the posture forbids plow's work in the repository (PLOW-PORT-CODE-HOST).
    pub fn forbids_work(&self) -> bool {
        self.approval_counts_on_own_pull_requests
            || self.can_change_approval_policy
            || self.can_change_branch_protection
            || self.can_change_permissions
            || self.permission >= PermissionLevel::Maintain
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HeadChecks {
    pub state: String,
    pub entries: Vec<HeadCheckEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HeadCheckEntry {
    pub name: String,
    pub state: String,
    pub ci_run: Option<crate::RunRef>,
}

/// Where a comment, a marker or a status goes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "on", rename_all = "snake_case")]
pub enum WriteTarget {
    PullRequest { pull_request: PullRequestRef },
    Issue { issue: IssueRef },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PushRequest {
    pub repository: RepoRef,
    pub branch: String,
    pub base: Sha,
    /// The patch, as a unified diff; the adapter makes the commit and pushes it through git.
    pub patch: String,
    pub message: String,
    pub force: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PullRequestDraft {
    pub repository: RepoRef,
    pub head_branch: String,
    pub base_branch: String,
    pub title: String,
    pub body: String,
}

/// The code host port. The write operations are the single writer's alone
/// (PLOW-ARCH-SINGLE-WRITER).
#[async_trait]
pub trait CodeHostPort: Send + Sync {
    fn manifest(&self) -> CapabilitiesManifest;
    fn permission_mapping(&self) -> Option<PermissionMapping>;
    fn markup_list(&self) -> Option<MarkupList>;
    fn write_surface(&self) -> Option<Vec<WriteOperation>>;
    /// Neutralizes every item of the markup list; `None` when the adapter publishes no list,
    /// and then only templated text may be written.
    fn sanitize(&self, text: &str) -> Option<String>;

    async fn resolve_repository(&self, repository: &RepoRef) -> PortResult<ResolvedRepository>;
    async fn protected_head(&self, query: &ProtectedHeadQuery) -> PortResult<ProtectedHeadAnswer>;
    async fn read_files(
        &self,
        repository: &RepoRef,
        commit: &Sha,
        paths: &[String],
    ) -> PortResult<BTreeMap<String, Option<String>>>;
    async fn read_branch_head(&self, repository: &RepoRef, branch: &str)
        -> PortResult<Option<Sha>>;
    async fn push(&self, request: &PushRequest) -> PortResult<Sha>;
    async fn open_or_update_pull_request(
        &self,
        draft: &PullRequestDraft,
    ) -> PortResult<PullRequestRef>;
    async fn mark_ready(&self, pull_request: &PullRequestRef) -> PortResult<()>;
    async fn read_pull_request(&self, pull_request: &PullRequestRef) -> PortResult<PullRequest>;
    async fn merge_at_head(
        &self,
        pull_request: &PullRequestRef,
        expected_head: &Sha,
    ) -> PortResult<MergeOutcome>;
    async fn read_merge_record(&self, pull_request: &PullRequestRef) -> PortResult<MergeRecord>;
    async fn read_approval_policy(&self, repository: &RepoRef) -> PortResult<ApprovalPolicy>;
    async fn post_comment(&self, target: &WriteTarget, text: &str) -> PortResult<CommentRef>;
    async fn post_thread(
        &self,
        pull_request: &PullRequestRef,
        path: &str,
        text: &str,
    ) -> PortResult<ThreadRef>;
    async fn read_comment(&self, comment: &CommentRef) -> PortResult<Comment>;
    async fn list_comments_since(
        &self,
        repository: &RepoRef,
        since: Option<&str>,
    ) -> PortResult<Vec<Comment>>;
    async fn read_thread(&self, thread: &ThreadRef) -> PortResult<Thread>;
    async fn set_marker(&self, target: &WriteTarget, marker: &str) -> PortResult<()>;
    async fn clear_marker(&self, target: &WriteTarget, marker: &str) -> PortResult<()>;
    async fn read_marker_events(&self, target: &WriteTarget) -> PortResult<Vec<MarkerEvent>>;
    async fn set_status(&self, repository: &RepoRef, commit: &Sha, state: &str) -> PortResult<()>;
    async fn read_head_checks(&self, pull_request: &PullRequestRef) -> PortResult<HeadChecks>;
    async fn read_actor(&self, actor: &ActorRef) -> PortResult<Actor>;
    async fn who_am_i(&self) -> PortResult<Actor>;
    /// An actor's permission level. A level the adapter cannot read is answered with the value
    /// under which the check refuses: `none` for [`PermissionPurpose::Grant`], `admin` for
    /// [`PermissionPurpose::Cap`] (PLOW-PORTS).
    async fn read_permission(
        &self,
        repository: &RepoRef,
        actor: &ActorRef,
        protected_branch: Option<&str>,
        purpose: PermissionPurpose,
    ) -> PortResult<PermissionAnswer>;
    async fn open_revert_pull_request(
        &self,
        pull_request: &PullRequestRef,
    ) -> PortResult<PullRequestRef>;
    async fn bot_posture(&self, repository: &RepoRef) -> PortResult<BotPosture>;
}
