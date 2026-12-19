//! The CI port (PLOW-PORT-CI).

use async_trait::async_trait;
use plow_protocol::RunProofKind;
use serde::{Deserialize, Serialize};

use crate::manifest::{CapabilitiesManifest, WorkloadIdentityProfile};
use crate::{ActorRef, CiProjectRef, JobRef, PortResult, RepoRef, RunRef, Sha};

/// Which identity starts a run (PLOW-ARCH-DRIVER).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Launcher {
    Attempts,
    StepRuns,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StartRequest {
    pub launcher: Launcher,
    pub project: CiProjectRef,
    pub branch: String,
    pub attempt_id: String,
    /// `attempt` or the step's name.
    pub run: String,
    /// The SHA an attempt runs at; absent for a step run.
    pub sha: Option<Sha>,
    /// The random start value, new for each start.
    pub start_value: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "answer", rename_all = "snake_case")]
pub enum StartAnswer {
    Started { run: RunRef },
    Queued { queue_item: String },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunState {
    Queued,
    Running,
    Succeeded,
    Failed,
    Cancelled,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StartedBy {
    pub actor: Option<ActorRef>,
    /// `push`, `schedule`, `manual`, `api`, `bot`, `unknown`.
    pub how: String,
    pub by_hand: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunInfo {
    pub run: RunRef,
    pub project: CiProjectRef,
    pub state: RunState,
    pub first_execution_only: bool,
    pub commit: Sha,
    pub branch: Option<String>,
    pub definition_sources: Vec<String>,
    pub started_by: StartedBy,
    /// `vm`, `gateway`, `key_broker`, `timeout`, `unknown`, ...; `unknown` when not given.
    pub failure_reason: Option<String>,
    pub timeout_seconds: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "proof", rename_all = "snake_case")]
pub enum RunProof {
    Token {
        token: String,
    },
    Signature {
        header: String,
        method: String,
        path: String,
        body_sha256_hex: String,
        step_ticket: Option<String>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProvenRun {
    pub run: RunRef,
    pub kind: RunProofKind,
    pub execution: u32,
    pub job: JobRef,
    pub definition_commit: Sha,
    /// For `read_back`, the public key accepted from the first line.
    pub accepted_key: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum ProveOutcome {
    Proven(ProvenRun),
    /// The proof does not verify (`identity_invalid`).
    Invalid {
        reason: String,
    },
    /// The proof verifies but is of another run, job or execution (`not_permitted`).
    NotThisRun {
        reason: String,
    },
    /// The key line is not visible yet (`precondition_failed`, ask again).
    NotYetVisible,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Artifact {
    pub bytes: Vec<u8>,
    pub digest: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProtectedCiPaths {
    pub paths: Vec<String>,
    pub outside_sources: Vec<String>,
    pub complete: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HardeningReport {
    pub passed: bool,
    /// The items of the hardening check that failed, by number (1 to 9), with what failed.
    pub failed: Vec<HardeningFailure>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HardeningFailure {
    pub item: u8,
    pub detail: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HardenedRepositoryKind {
    Attempts,
    Trusted,
}

#[async_trait]
pub trait CiPort: Send + Sync {
    fn manifest(&self) -> CapabilitiesManifest;
    fn workload_identity_profile(&self) -> Option<WorkloadIdentityProfile>;
    /// The adapter's hardening checklist: how it checks each item; `None` when unpublished.
    fn hardening_checklist(&self) -> Option<Vec<(u8, String)>>;

    async fn start_run(&self, request: &StartRequest) -> PortResult<StartAnswer>;
    async fn resolve_queue_item(&self, queue_item: &str) -> PortResult<Option<RunRef>>;
    async fn prove_run(&self, expected: &RunRef, proof: &RunProof) -> PortResult<ProveOutcome>;
    async fn rerun(&self, project: &CiProjectRef, task_id: &str) -> PortResult<RunRef>;
    async fn read_run(&self, run: &RunRef) -> PortResult<RunInfo>;
    async fn fetch_artifact(&self, run: &RunRef, name: &str) -> PortResult<Artifact>;
    async fn fetch_failed_logs(&self, run: &RunRef) -> PortResult<String>;
    async fn protected_paths(&self, repository: &RepoRef) -> PortResult<ProtectedCiPaths>;
    async fn verify_hardening(
        &self,
        project: &CiProjectRef,
        kind: HardenedRepositoryKind,
        definition_commit: &Sha,
    ) -> PortResult<HardeningReport>;
    /// A key a retried job keeps; `None` where every retry is a new run.
    fn idempotency_key_variable(&self) -> Option<String>;
}
